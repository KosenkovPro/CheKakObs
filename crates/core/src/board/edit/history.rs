use super::*;
use crate::UiLanguage;
use std::{collections::BTreeMap, fmt::Write, path::PathBuf, time::SystemTime};

#[derive(Clone)]
pub struct CanvasHistory {
    path: String,
    rev: String,
}
impl Board {
    pub fn history(&self, path: &str) -> CanvasHistory {
        CanvasHistory {
            path: path.into(),
            rev: self.revision.clone(),
        }
    }
}
#[derive(Clone)]
pub struct CanvasSnapshot {
    origin: String,
    key: CanvasHistory,
    file: PathBuf,
    hash: String,
    modified: SystemTime,
    bytes: u64,
}
impl CanvasSnapshot {
    pub fn origin(&self) -> &str {
        &self.origin
    }
    pub fn id(&self) -> &str {
        &self.hash
    }
    pub fn label(&self) -> String {
        self.label_in(UiLanguage::Ru)
    }
    pub fn label_in(&self, lang: UiLanguage) -> String {
        let date = jiff::Timestamp::try_from(self.modified)
            .map(|t| {
                t.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%d.%m.%Y %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|_| lang.text("Дата неизвестна", "Unknown date").into());
        let mut label = format!(
            "{date}   ·   {} {}   ·   {}",
            self.bytes,
            lang.text("Б", "B"),
            &self.hash[..10]
        );
        if self.origin != self.key.path {
            label.push_str(&format!(" · {}", self.origin));
        }
        label
    }
}
#[derive(Clone)]
pub struct CanvasStep {
    // Keep the original revision for disk verification, even after several moves.
    key: CanvasHistory,
    current_path: String,
    content: [u8; 32],
    previous: std::sync::Arc<str>,
}
impl CanvasStep {
    pub fn relocate(&mut self, old: &str, new: &str) {
        if let Some(path) = crate::relocated(&self.current_path, old, new) {
            self.current_path = path;
        }
    }
    pub fn same_step(&self, other: &Self) -> bool {
        self.current_path == other.current_path
            && self.key.path == other.key.path
            && self.key.rev == other.key.rev
            && std::sync::Arc::ptr_eq(&self.previous, &other.previous)
    }
    pub fn matches(&self, path: &str, board: &Board) -> bool {
        self.current_path == path
            && self.content == board.content
            && (self.key.path != path || self.key.rev == board.file_revision())
    }
    pub fn bytes(&self) -> usize {
        self.previous.len()
    }
}
#[derive(Default, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasObjectCounts {
    pub added: usize,
    pub removed: usize,
    pub modified: usize,
    // Index changes of byte-identical objects only. Inserting a preceding
    // object can also shift the index, without any intentional layer move.
    pub index_only: usize,
}

impl CanvasObjectCounts {
    fn describe(&self, lang: UiLanguage) -> String {
        format!(
            "+{} · −{} · {} {} · {} {}",
            self.added,
            self.removed,
            lang.text("изменено", "modified"),
            self.modified,
            lang.text("только позиция в списке", "index only"),
            self.index_only
        )
    }
}

#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasTextFormat {
    pub bom: bool,
    pub crlf: usize,
    pub lf: usize,
    pub cr: usize,
    pub final_newline: bool,
}

impl CanvasTextFormat {
    fn inspect(raw: &str) -> Self {
        let mut format = Self {
            bom: raw.starts_with('\u{feff}'),
            final_newline: raw.ends_with(['\n', '\r']),
            ..Default::default()
        };
        let mut bytes = raw.bytes().peekable();
        while let Some(b) = bytes.next() {
            match b {
                b'\r' if bytes.next_if_eq(&b'\n').is_some() => format.crlf += 1,
                b'\r' => format.cr += 1,
                b'\n' => format.lf += 1,
                _ => {}
            }
        }
        format
    }

    fn describe(&self, lang: UiLanguage) -> String {
        let flag = |set| {
            if set {
                lang.text("да", "yes")
            } else {
                lang.text("нет", "no")
            }
        };
        format!(
            "UTF-8 · BOM {} · CRLF {} · LF {} · CR {} · {} {}",
            flag(self.bom),
            self.crlf,
            self.lf,
            self.cr,
            lang.text("перенос в конце", "final newline"),
            flag(self.final_newline)
        )
    }
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasRestoreSummary {
    pub format_before: CanvasTextFormat,
    pub format_after: CanvasTextFormat,
    pub nodes: CanvasObjectCounts,
    pub edges: CanvasObjectCounts,
    pub fields_kept: usize,
    pub fields_changed: usize,
    pub fields_removed: usize,
    pub fields_added: usize,
    pub bytes_before: usize,
    pub bytes_after: usize,
}

pub struct CanvasRestore {
    summary: CanvasRestoreSummary,
    language: UiLanguage,
    key: CanvasHistory,
    snapshot: Option<CanvasSnapshot>,
    replacement: String,
    report: String,
    impact: String,
}
impl CanvasRestore {
    pub fn summary(&self) -> &CanvasRestoreSummary {
        &self.summary
    }
    pub fn language(&self) -> UiLanguage {
        self.language
    }
    pub fn impact(&self) -> &str {
        &self.impact
    }
    pub fn report(&self) -> &str {
        &self.report
    }
}
impl Vault {
    fn canvas_archive(&self, key: &CanvasHistory) -> Result<PathBuf> {
        if !self.is_board(&key.path) || !self.snapshots_enabled() {
            return Err("История холста недоступна".into());
        }
        self.state_dir("canvas-history", &self.checked_entry(&key.path)?)
    }
    pub fn canvas_history(&self, key: &CanvasHistory) -> Result<Vec<CanvasSnapshot>> {
        self.canvas_history_until(key, || false)
    }
    pub fn canvas_history_until(
        &self,
        key: &CanvasHistory,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<CanvasSnapshot>> {
        let dir = self.canvas_archive(key)?;
        self.read_canvas_revision(&key.path, &key.rev)?;
        let mut entries = Vec::new();
        for (origin, dir) in self.document_archives(&key.path, "canvas-history", dir, &cancelled)? {
            if !dir.try_exists().map_err(err)? {
                continue;
            }
            for entry in fs::read_dir(dir).map_err(err)? {
                if cancelled() {
                    return Err("Загрузка отменена".into());
                }
                let entry = entry.map_err(err)?;
                let file = entry.path();
                if file.extension().is_none_or(|s| s != "canvas")
                    || !entry.file_type().map_err(err)?.is_file()
                {
                    continue;
                }
                let Some((hash, _)) = file
                    .file_name()
                    .and_then(|s| s.to_str())
                    .and_then(|s| s.split_once('-'))
                else {
                    continue;
                };
                if hash == key.rev
                    || hash.len() != 64
                    || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    continue;
                }
                let meta = entry.metadata().map_err(err)?;
                entries.push(CanvasSnapshot {
                    origin: origin.clone(),
                    key: key.clone(),
                    hash: hash.to_owned(),
                    file,
                    modified: meta.modified().map_err(err)?,
                    bytes: meta.len(),
                });
            }
        }
        entries.sort_unstable_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| b.file.cmp(&a.file))
        });
        Ok(entries)
    }
    fn checked_snapshot(&self, s: &CanvasSnapshot) -> Result<String> {
        let dir = self.document_snapshot_dir(
            &s.key.path,
            "canvas-history",
            self.canvas_archive(&s.key)?,
            &s.origin,
        )?;
        let meta = fs::symlink_metadata(&s.file).map_err(err)?;
        if s.file.parent() != Some(&dir)
            || !meta.is_file()
            || meta.len() != s.bytes
            || meta.len() > LIMIT as u64
            || s.file.canonicalize().map_err(err)? != s.file
        {
            return Err("Снимок недоступен или изменился".into());
        }
        let (bytes, _pin) = crate::access::read_pinned(&s.file, LIMIT as u64)?;
        let raw = String::from_utf8(bytes).map_err(err)?;
        if raw.len() > LIMIT
            || raw.len() as u64 != s.bytes
            || self.revision(&s.origin, raw.as_bytes()) != s.hash
        {
            return Err("Не совпадает контрольная сумма снимка".into());
        }
        Ok(raw)
    }
    pub fn plan_canvas_restore(&self, s: &CanvasSnapshot) -> Result<CanvasRestore> {
        self.plan_canvas_restore_in(s, UiLanguage::Ru)
    }
    pub fn plan_canvas_restore_in(
        &self,
        s: &CanvasSnapshot,
        lang: UiLanguage,
    ) -> Result<CanvasRestore> {
        let old = self.read_canvas_revision(&s.key.path, &s.key.rev)?;
        let replacement = self.checked_snapshot(s)?;
        if replacement == old {
            return Err("Снимок совпадает с текущей версией холста".into());
        }
        self.compare_canvas(s.key.clone(), Some(s.clone()), &old, replacement, lang)
    }
    pub fn plan_canvas_step(&self, step: &CanvasStep) -> Result<CanvasRestore> {
        self.plan_canvas_step_in(step, UiLanguage::Ru)
    }
    pub fn plan_canvas_step_in(
        &self,
        step: &CanvasStep,
        lang: UiLanguage,
    ) -> Result<CanvasRestore> {
        let old = if step.current_path == step.key.path {
            self.read_canvas_revision(&step.key.path, &step.key.rev)?
        } else {
            let bytes = self.board_bytes(&step.current_path)?;
            if self.revision(&step.key.path, &bytes) != step.key.rev {
                return Err("Холст изменился после переноса".into());
            }
            String::from_utf8(bytes).map_err(err)?
        };
        let current = CanvasHistory {
            path: step.current_path.clone(),
            rev: self.revision(&step.current_path, old.as_bytes()),
        };
        self.compare_canvas(current, None, &old, step.previous.to_string(), lang)
    }
    fn compare_canvas(
        &self,
        key: CanvasHistory,
        snapshot: Option<CanvasSnapshot>,
        old: &str,
        replacement: String,
        lang: UiLanguage,
    ) -> Result<CanvasRestore> {
        let label = snapshot
            .as_ref()
            .map(|s| s.label_in(lang))
            .unwrap_or_else(|| {
                lang.text("Шаг текущего сеанса", "Current session step")
                    .into()
            });
        let mut report = format!(
            "{label} · {} → {} {}\n",
            old.len(),
            replacement.len(),
            lang.text("Б", "B")
        );
        let before = self.inspect_canvas(&key.path, old)?;
        let after = self.inspect_canvas(&key.path, &replacement)?;
        let left: BTreeMap<_, _> = before
            .extra
            .iter()
            .map(|f| (f.identity(), f.member))
            .collect();
        let right: BTreeMap<_, _> = after
            .extra
            .iter()
            .map(|f| (f.identity(), f.member))
            .collect();
        let mut kept = 0;
        let mut changed = 0;
        for (key, value) in &left {
            match right.get(key) {
                Some(new) if new == value => kept += 1,
                Some(_) => changed += 1,
                None => {}
            }
        }
        let shared = kept + changed;
        let mut summary = CanvasRestoreSummary {
            format_before: CanvasTextFormat::inspect(old),
            format_after: CanvasTextFormat::inspect(&replacement),
            nodes: CanvasObjectCounts::default(),
            edges: CanvasObjectCounts::default(),
            fields_kept: kept,
            fields_changed: changed,
            fields_removed: left.len() - shared,
            fields_added: right.len() - shared,
            bytes_before: old.len(),
            bytes_after: replacement.len(),
        };
        let impact = format!(
            "{} · {} {kept} · {} {changed} · {} {} · {} {}",
            lang.text("Дополнительные поля", "Extra fields"),
            lang.text("без изменений", "unchanged"),
            lang.text("заменятся", "replaced"),
            lang.text("удалятся", "removed"),
            summary.fields_removed,
            lang.text("добавятся", "added"),
            summary.fields_added
        );
        let _ = writeln!(report, "{impact}");
        if summary.format_before != summary.format_after {
            let _ = writeln!(report, "− {}", summary.format_before.describe(lang));
            let _ = writeln!(report, "+ {}", summary.format_after.describe(lang));
        }
        let summary_at = report.len();
        let titles = [
            lang.text("Карточки и группы", "Cards and groups"),
            lang.text("Связи", "Connections"),
        ];
        for (i, title) in titles.into_iter().enumerate() {
            let counts = if i == 0 {
                &mut summary.nodes
            } else {
                &mut summary.edges
            };
            let left = &before.items[i];
            let right = &after.items[i];
            let _ = writeln!(report, "\n{title} · {} → {}", left.len(), right.len());
            for (id, (index, raw)) in left {
                match right.get(id) {
                    None => {
                        counts.removed += 1;
                        let _ = writeln!(report, "− {id:?} · {raw}");
                    }
                    Some((j, new)) if new != raw => {
                        counts.modified += 1;
                        let _ = writeln!(
                            report,
                            "{id:?} · [{}] → [{}]\n− {raw}\n+ {new}",
                            index + 1,
                            j + 1
                        );
                    }
                    Some((j, _)) if j != index => {
                        counts.index_only += 1;
                        let _ = writeln!(
                            report,
                            "{id:?} · {} [{}] → [{}]",
                            lang.text("порядок", "index"),
                            index + 1,
                            j + 1
                        );
                    }
                    _ => {}
                }
            }
            for (id, (_, raw)) in right {
                if !left.contains_key(id) {
                    counts.added += 1;
                    let _ = writeln!(report, "+ {id:?} · {raw}");
                }
            }
        }
        report.insert_str(
            summary_at,
            &format!(
                "{} · {}\n{} · {}\n",
                titles[0],
                summary.nodes.describe(lang),
                titles[1],
                summary.edges.describe(lang)
            ),
        );
        for (label, data, other, old) in [
            (lang.text("Сейчас", "Current"), &before, &right, true),
            (lang.text("В снимке", "Proposed"), &after, &left, false),
        ] {
            let _ = writeln!(
                report,
                "\n{label} · {} · {}",
                lang.text("дополнительные поля", "extra fields"),
                data.extra.len()
            );
            for field in &data.extra {
                let action = match other.get(&field.identity()) {
                    Some(&value) if value == field.member => lang.text("Сохранится", "Unchanged"),
                    Some(_) if old => lang.text("Заменится", "Replaced"),
                    Some(_) => lang.text("После замены", "After replacement"),
                    None if old => lang.text("Удалится", "Removed"),
                    None => lang.text("Добавится", "Added"),
                };
                let _ = writeln!(report, "{}", field.describe(action));
            }
        }
        Ok(CanvasRestore {
            summary,
            language: lang,
            key,
            snapshot,
            replacement,
            report,
            impact,
        })
    }
    pub(crate) fn archived_canvas_fields(&self, path: &str, raw: &str) -> Result<String> {
        let inspected = self.inspect_canvas(path, raw)?;
        let mut fields = String::new();
        for field in inspected.extra {
            let _ = writeln!(fields, "{}", field.describe("Canvas"));
        }
        Ok(fields)
    }

    fn inspect_canvas<'a>(&self, path: &str, raw: &'a str) -> Result<Inspection<'a>> {
        let board = self.decode_board(path, raw.as_bytes())?;
        if board.nodes.len() > 3000
            || board.edges.len() > 6000
            || board.nodes.iter().any(|n| {
                n.width > 1_000_000
                    || n.height > 1_000_000
                    || n.x.unsigned_abs() > 8_000_000
                    || n.y.unsigned_abs() > 8_000_000
            })
        {
            return Err("Холст превышает пределы просмотра".into());
        }
        let (cursor, _) = Cursor::parse(raw, "history", HashSet::new())?;
        let mut data = Inspection {
            items: Default::default(),
            extra: cursor.extra,
        };
        for (i, ranges) in cursor.objects.into_iter().enumerate() {
            for (j, range) in ranges.into_iter().enumerate() {
                let id = if i == 0 {
                    &board.nodes[j].id
                } else {
                    &board.edges[j].id
                };
                data.items[i].insert(id.clone(), (j, &raw[range]));
            }
        }
        Ok(data)
    }
    pub fn restore_canvas(&self, plan: &CanvasRestore, reviewed: bool) -> Result<()> {
        self.restore_canvas_with_undo(plan, reviewed).map(drop)
    }
    pub fn restore_canvas_with_undo(
        &self,
        plan: &CanvasRestore,
        reviewed: bool,
    ) -> Result<Option<CanvasStep>> {
        if !reviewed {
            return Err("Проверьте изменения и дополнительные поля".into());
        }
        self.write_canvas_step(
            &plan.key.path,
            &plan.key.rev,
            &plan.replacement,
            plan.snapshot.as_ref(),
        )
    }
    pub(super) fn write_canvas_step(
        &self,
        path: &str,
        rev: &str,
        replacement: &str,
        snapshot: Option<&CanvasSnapshot>,
    ) -> Result<Option<CanvasStep>> {
        self.write_canvas_step_checked(path, rev, replacement, snapshot, None)
    }

    pub(super) fn write_canvas_step_checked(
        &self,
        path: &str,
        rev: &str,
        replacement: &str,
        snapshot: Option<&CanvasSnapshot>,
        mention: Option<&super::MentionTarget>,
    ) -> Result<Option<CanvasStep>> {
        // Keep the referenced note claimed until the Canvas replacement finishes.
        let claim = mention
            .map(|m| self.pin_mention_target(&m.path, &m.revision))
            .transpose()?;
        let kind = if snapshot.is_some() {
            crate::DocumentKind::RestoreCanvas
        } else {
            crate::DocumentKind::Canvas
        };
        let mut inverse = None;
        let next = self.write_document_guarded(
            path,
            rev,
            None,
            kind,
            |current| {
                if let Some(s) = snapshot
                    && self.checked_snapshot(s)? != replacement
                {
                    return Err("Снимок изменился".into());
                }
                if current != replacement {
                    inverse = Some(std::sync::Arc::<str>::from(current));
                }
                Ok(replacement.to_owned())
            },
            |_| {
                if let (Some(target), Some(pin)) = (mention, claim.as_ref()) {
                    pin.verify(self, path, [target.address.as_str()])?;
                }
                Ok(())
            },
        )?;
        Ok(inverse.map(|previous| CanvasStep {
            current_path: path.into(),
            content: *blake3::hash(replacement.as_bytes()).as_bytes(),
            key: CanvasHistory {
                path: path.into(),
                rev: next,
            },
            previous,
        }))
    }
}
struct Inspection<'a> {
    items: [BTreeMap<String, (usize, &'a str)>; 2],
    extra: Vec<Field<'a>>,
}

#[test]
fn canvas_summary_preserves_content_and_counts_equal_size_replacements() {
    let dir = tempfile::tempdir().unwrap();
    let a = r#"{"id":"a","x":0,"y":0,"width":80,"height":90,"type":"text","text":"Сейчас · Connections"}"#;
    let b = a.replace(r#""a""#, r#""b""#);
    let c = a.replace(r#""a""#, r#""c""#);
    let d = a.replace(r#""a""#, r#""d""#);
    let edited = b.replace("Сейчас", "В снимке");
    let old = format!("\u{feff}{{\"future\":1.00,\r\n\"nodes\":[{a},{b},{c}]}}\r\n");
    let new = format!("{{\"future\":1.0,\n\"nodes\":[{edited},{a},{d}]}}");
    let path = "Changes.canvas";
    fs::write(dir.path().join(path), &old).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let key = v.board(path).unwrap().history(path);
    let p = v
        .compare_canvas(key, None, &old, new.clone(), UiLanguage::En)
        .unwrap();
    let s = p.summary();
    assert_eq!(
        (
            s.nodes.added,
            s.nodes.removed,
            s.nodes.modified,
            s.nodes.index_only
        ),
        (1, 1, 1, 1)
    );
    assert_eq!(s.fields_changed, 1);
    assert!(s.format_before.bom && s.format_before.final_newline);
    assert_eq!(
        (s.format_before.crlf, s.format_before.lf, s.format_before.cr),
        (2, 0, 0)
    );
    assert!(!s.format_after.bom && !s.format_after.final_newline);
    assert_eq!(s.format_after.lf, 1);
    assert_eq!(CanvasTextFormat::inspect("\r\r\n").cr, 1);
    assert!(p.report().contains("Cards and groups · 3 → 3"));
    assert!(p.report().contains("Сейчас · Connections"));
    assert!(p.report().contains("В снимке · Connections"));
    assert!(p.report().contains("1.00"));
    assert_eq!(p.replacement, new);
    assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), old);
}

#[test]
fn canvas_restore_checks_both_revisions_and_keeps_a_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let path = "A.canvas";
    let file = dir.path().join(path);
    let raw = "\u{feff}{\"future\":1.00,\"nodes\":[{\"id\":\"a\",\"x\":0,\"y\":0,\"width\":80,\"height\":90,\"type\":\"text\",\"text\":\"Порт\",\"extra\":true}]}\r\n";
    fs::write(&file, raw).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let b = v.board(path).unwrap();
    let key = b.history(path);
    assert!(v.canvas_history(&key).unwrap().is_empty());
    let patch = v
        .plan_card_text(&b.card_draft(path, "a").unwrap(), "Маяк")
        .unwrap();
    v.apply_card(&patch, true).unwrap();
    assert!(v.canvas_history(&key).is_err());
    let new = raw.replace("Порт", "Маяк");
    let key = v.board(path).unwrap().history(path);
    let items = v.canvas_history(&key).unwrap();
    assert_eq!(items.len(), 1);
    let first = &items[0];
    let plan = v.plan_canvas_restore(first).unwrap();
    assert!(plan.report().contains("Маяк") && plan.report().contains("Порт"));
    assert_eq!(plan.report().matches("1.00").count(), 2);
    assert!(v.restore_canvas(&plan, false).is_err());
    fs::write(&first.file, raw.replace("Порт", "Курс")).unwrap();
    assert!(v.plan_canvas_restore(first).is_err());
    assert!(v.restore_canvas(&plan, true).is_err());
    fs::write(&first.file, raw).unwrap();
    fs::write(&file, format!("{new} ")).unwrap();
    assert!(v.restore_canvas(&plan, true).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), format!("{new} "));
    fs::write(&file, &new).unwrap();
    let prefs = v.workspace().unwrap();
    let mut off = prefs.clone();
    off.recovery_enabled = false;
    v.save_workspace(&prefs, &off).unwrap();
    assert!(v.canvas_history(&key).is_err());
    assert!(v.restore_canvas(&plan, true).is_err());
    v.save_workspace(&off, &prefs).unwrap();
    crate::FAIL_SYNC.set(Some(1));
    let failure = v.restore_canvas(&plan, true);
    crate::FAIL_SYNC.set(None);
    assert!(failure.is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), new);
    v.restore_canvas(&plan, true).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    assert!(v.restore_canvas(&plan, true).is_err());
    let undo = v
        .canvas_history(&v.board(path).unwrap().history(path))
        .unwrap();
    assert_eq!(undo.len(), 1);
    v.restore_canvas(&v.plan_canvas_restore(&undo[0]).unwrap(), true)
        .unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), new);
    for bad in [
        raw.replace("\"future\":", "\"future\":1,\"future\":"),
        raw.replace("\"width\":80", "\"width\":0"),
        raw.replace("\"x\":0", "\"x\":9000001"),
        raw.replace("\"type\":\"text\"", "\"type\":\"unknown\""),
    ] {
        let hash = v.revision(path, bad.as_bytes());
        let target = first.file.with_file_name(format!("{hash}-bad.canvas"));
        fs::write(&target, bad).unwrap();
        let items = v.canvas_history(&key).unwrap();
        let bad = items.iter().find(|s| s.file == target).unwrap();
        assert!(v.plan_canvas_restore(bad).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), new);
    }
}
