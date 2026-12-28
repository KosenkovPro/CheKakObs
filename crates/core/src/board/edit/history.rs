use super::*;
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
    key: CanvasHistory,
    file: PathBuf,
    hash: String,
    modified: SystemTime,
    bytes: u64,
}
impl CanvasSnapshot {
    pub fn id(&self) -> &str {
        &self.hash
    }
    pub fn label(&self) -> String {
        let date = jiff::Timestamp::try_from(self.modified)
            .map(|t| {
                t.to_zoned(jiff::tz::TimeZone::system())
                    .strftime("%d.%m.%Y %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|_| "Дата неизвестна".into());
        format!("{date}   ·   {} Б   ·   {}", self.bytes, &self.hash[..10])
    }
}
#[derive(Clone)]
pub struct CanvasStep {
    key: CanvasHistory,
    previous: std::sync::Arc<str>,
}
impl CanvasStep {
    pub fn same_step(&self, other: &Self) -> bool {
        self.key.path == other.key.path
            && self.key.rev == other.key.rev
            && std::sync::Arc::ptr_eq(&self.previous, &other.previous)
    }
    pub fn matches(&self, path: &str, board: &Board) -> bool {
        self.key.path == path && self.key.rev == board.file_revision()
    }
    pub fn bytes(&self) -> usize {
        self.previous.len()
    }
}
pub struct CanvasRestore {
    key: CanvasHistory,
    snapshot: Option<CanvasSnapshot>,
    replacement: String,
    report: String,
    impact: String,
}
impl CanvasRestore {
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
        if !dir.try_exists().map_err(err)? {
            return Ok(vec![]);
        }
        let mut entries = Vec::new();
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
            if hash == key.rev || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let meta = entry.metadata().map_err(err)?;
            entries.push(CanvasSnapshot {
                key: key.clone(),
                hash: hash.to_owned(),
                file,
                modified: meta.modified().map_err(err)?,
                bytes: meta.len(),
            });
        }
        entries.sort_unstable_by(|a, b| {
            b.modified
                .cmp(&a.modified)
                .then_with(|| b.file.cmp(&a.file))
        });
        Ok(entries)
    }
    fn checked_snapshot(&self, s: &CanvasSnapshot) -> Result<String> {
        let dir = self.canvas_archive(&s.key)?;
        let meta = fs::symlink_metadata(&s.file).map_err(err)?;
        if s.file.parent() != Some(&dir)
            || !meta.is_file()
            || meta.len() != s.bytes
            || meta.len() > LIMIT as u64
            || s.file.canonicalize().map_err(err)? != s.file
        {
            return Err("Снимок недоступен или изменился".into());
        }
        let mut raw = String::new();
        fs::File::open(&s.file)
            .map_err(err)?
            .take(LIMIT as u64 + 1)
            .read_to_string(&mut raw)
            .map_err(err)?;
        if raw.len() > LIMIT || self.revision(&s.key.path, raw.as_bytes()) != s.hash {
            return Err("Не совпадает контрольная сумма снимка".into());
        }
        Ok(raw)
    }
    pub fn plan_canvas_restore(&self, s: &CanvasSnapshot) -> Result<CanvasRestore> {
        let old = self.read_canvas_revision(&s.key.path, &s.key.rev)?;
        let replacement = self.checked_snapshot(s)?;
        self.compare_canvas(s.key.clone(), Some(s.clone()), &old, replacement)
    }
    pub fn plan_canvas_step(&self, step: &CanvasStep) -> Result<CanvasRestore> {
        let old = self.read_canvas_revision(&step.key.path, &step.key.rev)?;
        self.compare_canvas(step.key.clone(), None, &old, step.previous.to_string())
    }
    fn compare_canvas(
        &self,
        key: CanvasHistory,
        snapshot: Option<CanvasSnapshot>,
        old: &str,
        replacement: String,
    ) -> Result<CanvasRestore> {
        let label = snapshot
            .as_ref()
            .map(CanvasSnapshot::label)
            .unwrap_or_else(|| "Шаг текущего сеанса".into());
        let mut report = format!("{label} · {} → {} Б\n", old.len(), replacement.len());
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
        let impact = format!(
            "Дополнительные поля · без изменений {kept} · заменятся {changed} · удалятся {} · добавятся {}",
            left.len() - shared,
            right.len() - shared
        );
        let _ = writeln!(report, "{impact}");
        for (i, title) in ["Карточки и группы", "Связи"].into_iter().enumerate()
        {
            let left = &before.items[i];
            let right = &after.items[i];
            let _ = writeln!(report, "\n{title} · {} → {}", left.len(), right.len());
            for (id, (index, raw)) in left {
                match right.get(id) {
                    None => {
                        let _ = writeln!(report, "− {id:?} · {raw}");
                    }
                    Some((j, new)) if new != raw => {
                        let _ = writeln!(
                            report,
                            "{id:?} · [{}] → [{}]\n− {raw}\n+ {new}",
                            index + 1,
                            j + 1
                        );
                    }
                    Some((j, _)) if j != index => {
                        let _ = writeln!(report, "{id:?} · порядок [{}] → [{}]", index + 1, j + 1);
                    }
                    _ => {}
                }
            }
            for (id, (_, raw)) in right {
                if !left.contains_key(id) {
                    let _ = writeln!(report, "+ {id:?} · {raw}");
                }
            }
        }
        for (label, data, other, old) in [
            ("Сейчас", &before, &right, true),
            ("В снимке", &after, &left, false),
        ] {
            let _ = writeln!(
                report,
                "\n{label} · дополнительные поля · {}",
                data.extra.len()
            );
            for field in &data.extra {
                let action = match other.get(&field.identity()) {
                    Some(&value) if value == field.member => "Сохранится",
                    Some(_) if old => "Заменится",
                    Some(_) => "После замены",
                    None if old => "Удалится",
                    None => "Добавится",
                };
                let _ = writeln!(report, "{}", field.describe(action));
            }
        }
        Ok(CanvasRestore {
            key,
            snapshot,
            replacement,
            report,
            impact,
        })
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
        let kind = if snapshot.is_some() {
            crate::DocumentKind::RestoreCanvas
        } else {
            crate::DocumentKind::Canvas
        };
        let mut inverse = None;
        let next = self.write_document(path, rev, None, kind, |current| {
            if let Some(s) = snapshot
                && self.checked_snapshot(s)? != replacement
            {
                return Err("Снимок изменился".into());
            }
            if current != replacement {
                inverse = Some(std::sync::Arc::<str>::from(current));
            }
            Ok(replacement.to_owned())
        })?;
        Ok(inverse.map(|previous| CanvasStep {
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
