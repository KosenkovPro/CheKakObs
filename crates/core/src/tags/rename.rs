//! A journal contains tag tokens and revisions, never the surrounding note.
use super::{matches, occurrences, tag_key, tag_name, valid};
use crate::{Claims, Result, Vault, preferences, properties};
use serde::{Deserialize, Serialize};
mod canvas;
pub use canvas::CanvasReview;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenamePlan {
    from: String,
    to: String,
    merge: bool,
    files: Vec<File>,
    canvases: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    path: String,
    before: String,
    after: String,
    edits: Vec<Change>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    ordinal: usize,
    row: usize,
    old: String,
    new: String,
}

fn name(raw: &str) -> Result<&str> {
    tag_name(raw).ok_or_else(|| "Проверьте имя тега".into())
}

pub fn nested_name(source: &str, parent: Option<&str>) -> Result<String> {
    let source = name(source)?;
    let leaf = source.rsplit('/').next().unwrap();
    let Some(parent) = parent else {
        return Ok(name(leaf)?.to_owned());
    };
    let parent = name(parent)?;
    if matches(&parent.to_lowercase(), &source.to_lowercase()) {
        return Err("Нельзя переместить тег внутрь своей ветки".into());
    }
    let target = format!("{parent}/{leaf}");
    name(&target)?;
    Ok(target)
}

impl RenamePlan {
    pub fn source(&self) -> &str {
        &self.from
    }
    pub fn target(&self) -> &str {
        &self.to
    }
    pub fn merging(&self) -> bool {
        self.merge
    }
    pub fn canvases(&self) -> &[String] {
        &self.canvases
    }
    pub fn files(&self) -> impl ExactSizeIterator<Item = (&str, usize, usize)> {
        self.files
            .iter()
            .map(|file| (file.path.as_str(), file.edits[0].row, file.edits.len()))
    }
    pub fn contains(&self, path: &str) -> bool {
        self.files
            .binary_search_by(|file| file.path.as_str().cmp(path))
            .is_ok()
    }
    pub fn token(&self) -> String {
        crate::hash(&serde_json::to_vec(self).expect("tag plan"))
    }
}

// Use component boundaries rather than the folded byte length. Unicode case
// conversion can change the number of bytes before the untouched suffix.
fn retarget(original: &str, from: &str, to: &str) -> Result<String> {
    let levels = from.split('/').count();
    let suffix = original.splitn(levels + 1, '/').nth(levels);
    let next = suffix.map_or_else(|| to.into(), |tail| format!("{to}/{tail}"));
    if !valid(&next) {
        return Err("Недопустимый вложенный тег".into());
    }
    Ok(next)
}

fn changes(text: &str, from: &str, to: &str) -> Result<Vec<Change>> {
    let mut edits = Vec::new();
    visit_changes(text, from, to, |_, change| {
        edits.push(change);
        Ok(())
    })?;
    Ok(edits)
}

fn visit_changes(
    text: &str,
    from: &str,
    to: &str,
    mut emit: impl FnMut(&std::ops::Range<usize>, Change) -> Result<()>,
) -> Result<()> {
    let body_start = text.len() - properties::body(text).len();
    let tags = occurrences(text);
    let mut fields = None;
    let mut row = 0;
    let mut at = 0;
    for (ordinal, tag) in tags.iter().enumerate() {
        if !matches(&tag.name.to_lowercase(), from) {
            continue;
        }
        let target = retarget(&tag.name, from, to)?;
        if tag.name == target {
            continue;
        }
        let old = text
            .get(tag.span.clone())
            .ok_or("Границы тега изменились")?;
        let new = if tag.span.start < body_start {
            if fields.is_none() {
                fields = Some(properties::fields(text)?);
            }
            let value = fields
                .as_ref()
                .unwrap()
                .iter()
                .filter(|f| tag_key(&f.key) && !f.read_only)
                .flat_map(|f| &f.values)
                .find(|v| v.span == tag.span)
                .ok_or("Тег в YAML недоступен для записи")?;
            let next = value.text.replacen(&tag.name, &target, 1);
            properties::edit_value(text, value, &next)?.1
        } else {
            if old.strip_prefix('#') != Some(tag.name.as_str()) {
                return Err("Не удалось проверить исходную разметку тега".into());
            }
            format!("#{target}")
        };
        row += text
            .get(at..tag.span.start)
            .ok_or("Неверный порядок тегов")?
            .bytes()
            .filter(|b| *b == b'\n')
            .count();
        at = tag.span.start;
        emit(
            &tag.span,
            Change {
                ordinal,
                row,
                old: old.into(),
                new,
            },
        )?;
    }
    Ok(())
}

fn rewrite(text: &str, edits: &[Change], undo: bool) -> Result<String> {
    let tags = occurrences(text);
    let mut next = String::with_capacity(text.len());
    let mut at = 0;
    for edit in edits {
        let span = &tags.get(edit.ordinal).ok_or("Тег не найден")?.span;
        let (old, new) = if undo {
            (&edit.new, &edit.old)
        } else {
            (&edit.old, &edit.new)
        };
        if text.get(span.clone()) != Some(old.as_str()) || new.contains(['\n', '\r', '\0']) {
            return Err("Разметка тега изменилась".into());
        }
        next.push_str(text.get(at..span.start).ok_or("Пересечение тегов")?);
        next.push_str(new);
        at = span.end;
    }
    next.push_str(&text[at..]);
    Ok(next)
}

impl Vault {
    pub fn pending_tag_rename(&self) -> Result<Option<RenamePlan>> {
        let plan: Option<RenamePlan> =
            preferences::read(&self.state_dir("tag-rename", &self.root)?)?;
        if let Some(p) = &plan
            && (p.files.is_empty()
                || p.files.iter().any(|file| file.edits.is_empty())
                || p.files.windows(2).any(|w| w[0].path >= w[1].path)
                || !p
                    .files
                    .iter()
                    .filter(|f| self.is_board(&f.path))
                    .map(|f| &f.path)
                    .eq(p.canvases.iter())
                || !valid(&p.from)
                || !valid(&p.to))
        {
            return Err("Журнал тегов повреждён".into());
        }
        Ok(plan)
    }

    pub fn plan_tag_rename(
        &self,
        from: &str,
        to: &str,
        cancel: impl Fn() -> bool,
    ) -> Result<RenamePlan> {
        if self.pending_tag_rename()?.is_some() {
            return Err("Сначала завершите восстановление тегов".into());
        }
        let (from, to) = (name(from)?, name(to)?);
        let source = from.to_lowercase();
        let target = to.to_lowercase();
        let mut plan = RenamePlan {
            from: from.into(),
            to: to.into(),
            merge: false,
            files: Vec::new(),
            canvases: Vec::new(),
        };
        for path in self.paths.iter().chain(&self.canvases) {
            if cancel() {
                return Err("Просмотр отменён".into());
            }
            let tags = self
                .tags_for_file(path)
                .map_err(|e| format!("{path} · {e}"))?;
            plan.merge |= source != target && tags.contains(to, true);
            if !tags.contains(from, true) {
                continue;
            }
            if self.is_board(path) {
                if let Some(file) = self
                    .plan_tag_canvas(path, &source, to)
                    .map_err(|e| format!("{path} · {e}"))?
                {
                    plan.canvases.push(path.clone());
                    plan.files.push(file);
                }
                continue;
            }
            let prepare = || -> Result<Option<File>> {
                let note = self.read(path)?;
                let edits = changes(&note.text, &source, to)?;
                if edits.is_empty() {
                    return Ok(None);
                }
                let next = rewrite(&note.text, &edits, false)?;
                if rewrite(&next, &edits, true)? != note.text {
                    return Err("Не удалось проверить обратное изменение тегов".into());
                }
                let after = self.revision(path, note.encoded(&next)?.as_bytes());
                Ok(Some(File {
                    path: path.clone(),
                    before: note.rev,
                    after,
                    edits,
                }))
            };
            if let Some(file) = prepare().map_err(|e| format!("{path} · {e}"))? {
                plan.files.push(file);
            }
        }
        plan.files.sort_by(|a, b| a.path.cmp(&b.path));
        plan.canvases.sort();
        if plan.files.is_empty() {
            return Err("Нет изменений тегов".into());
        }
        Ok(plan)
    }
}

impl Vault {
    fn write_tag_file(
        &self,
        file: &File,
        plan: &RenamePlan,
        undo: bool,
        claims: &mut Claims,
    ) -> Result<()> {
        let path = &file.path;
        if self.is_board(path) {
            return self.write_tag_canvas(file, plan, undo, claims);
        }
        let note = self.read(path)?;
        if undo && note.rev == file.before {
            return Ok(());
        }
        let (expected, result) = if undo {
            (&file.after, &file.before)
        } else {
            (&file.before, &file.after)
        };
        if &note.rev != expected {
            return Err("Ревизия изменилась".into());
        }
        let next = rewrite(&note.text, &file.edits, undo)?;
        // Treat every journal as untrusted. Regenerate the exact forward
        // changes before allowing even a recovery write.
        let original = if undo { &next } else { &note.text };
        if self.revision(path, note.encoded(&next)?.as_bytes()) != *result
            || changes(original, &plan.from.to_lowercase(), &plan.to)? != file.edits
        {
            return Err("Изменения не совпадают с просмотром".into());
        }
        let claim = claims.get_mut(path).ok_or("Нет блокировки заметки")?;
        self.save_journaled(path, expected, &next, claim, &mut false)?;
        Ok(())
    }

    fn restore_tag_files(
        &self,
        plan: &RenamePlan,
        files: &[File],
        claims: &mut Claims,
    ) -> Result<()> {
        let mut errors = Vec::new();
        for file in files.iter().rev() {
            if let Err(e) = self
                .claim_tag_file(file, claims)
                .and_then(|_| self.write_tag_file(file, plan, true, claims))
            {
                errors.push(format!("{} · {e}", file.path));
            }
        }
        if let Some(first) = errors.first() {
            return Err(format!(
                "Не восстановлено файлов · {}. {first}",
                errors.len()
            ));
        }
        preferences::store(
            &self.state_dir("tag-rename", &self.root)?,
            &Some(plan.clone()),
            &None,
        )
    }

    pub fn recover_tag_rename(
        &self,
        plan: &RenamePlan,
        review: &CanvasReview,
        reviewed: usize,
    ) -> Result<()> {
        review.check(plan, reviewed)?;
        let dir = self.state_dir("tag-rename", &self.root)?;
        let _batch = Vault::writer(&self.property_journal()?.join("operation"))?;
        let _guard = Vault::writer(&dir.join("operation"))?;
        if self.pending_tag_rename()?.as_ref() != Some(plan) {
            return Err("Журнал тегов изменился".into());
        }
        self.restore_tag_files(plan, &plan.files, &mut Claims::new())
    }

    pub fn apply_tag_rename(
        &self,
        plan: &RenamePlan,
        confirm_merge: bool,
        review: &CanvasReview,
        reviewed: usize,
    ) -> Result<()> {
        review.check(plan, reviewed)?;
        if plan.merge && !confirm_merge {
            return Err("Подтвердите объединение тегов".into());
        }
        let dir = self.state_dir("tag-rename", &self.root)?;
        let _batch = Vault::writer(&self.property_journal()?.join("operation"))?;
        let _guard = Vault::writer(&dir.join("operation"))?;
        if self.pending_base_range()? || self.pending_property_rename()?.is_some() {
            return Err("Сначала завершите восстановление Bases или свойств".into());
        }
        let mut claims = Claims::new();
        for file in &plan.files {
            self.claim_tag_file(file, &mut claims)?;
        }
        if self.rescan(&[])?.is_some()
            || self.plan_tag_rename(&plan.from, &plan.to, || false)? != *plan
        {
            return Err("Состав тегов изменился. Повторите просмотр".into());
        }
        for file in &plan.files {
            if !self.is_board(&file.path) && crate::pair::has_draft(self, &file.path)? {
                return Err(format!("Проверьте черновик · {}", file.path));
            }
            crate::access::writable(&self.checked_entry(&file.path)?)
                .map_err(|e| format!("{} · {e}", file.path))?;
        }
        let journal = Some(plan.clone());
        preferences::store(&dir, &None, &journal)?;
        for (i, file) in plan.files.iter().enumerate() {
            if let Err(reason) = self.write_tag_file(file, plan, false, &mut claims) {
                self.restore_tag_files(plan, &plan.files[..=i], &mut claims)?;
                return Err(format!("Изменения отменены · {} · {reason}", file.path));
            }
        }
        preferences::store(&dir, &journal, &None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn draft_created_after_tag_review_blocks_the_whole_batch() {
        let dir = tempfile::tempdir().unwrap();
        for path in ["A.md", "B.md"] {
            fs::write(dir.path().join(path), "#Old\r\n").unwrap();
        }
        let v = Vault::open(dir.path()).unwrap();
        let plan = v.plan_tag_rename("Old", "New", || false).unwrap();
        let review = v.review_tag_canvases(&plan).unwrap();
        let mut slot = None;
        v.checkpoint("B.md", "local #Old", &mut slot).unwrap();
        assert!(v.apply_tag_rename(&plan, false, &review, 0).is_err());
        assert!(v.pending_tag_rename().unwrap().is_none());
        assert!(v.verify_draft("B.md", slot.as_ref().unwrap()).unwrap());
        for path in ["A.md", "B.md"] {
            assert_eq!(fs::read(dir.path().join(path)).unwrap(), b"#Old\r\n");
        }
    }

    #[test]
    fn move_preserves_descendants_and_rejects_cycles() {
        assert_eq!(
            nested_name("old/Leaf", Some("#Parent")).unwrap(),
            "Parent/Leaf"
        );
        assert_eq!(nested_name("old/Leaf", None).unwrap(), "Leaf");
        assert!(nested_name("root", Some("ROOT/leaf")).is_err());
        assert_eq!(
            retarget("İ/Leaf/子", "i\u{307}", "Step").unwrap(),
            "Step/Leaf/子"
        );
    }

    #[test]
    fn reviewed_branch_rename_preserves_yaml_code_comments_and_original_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.md");
        let body = "\u{feff}---\r\ntags: [Root, '#root/Leaf'] # Root\r\nother: Root\r\n---\r\n#ROOT/Leaf #Rooted \x60#Root\x60 %% #root %%\r\n";
        let expected = "\u{feff}---\r\ntags: [Parent, '#Parent/Leaf'] # Root\r\nother: Root\r\n---\r\n#Parent/Leaf #Rooted \x60#Root\x60 %% #root %%\r\n";
        fs::write(&path, body).unwrap();
        let other = dir.path().join("B.md");
        fs::write(&other, "#Parent").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let plan = v.plan_tag_rename("Root", "Parent", || false).unwrap();
        assert_eq!(plan.files().collect::<Vec<_>>(), [("A.md", 1, 3)]);
        assert!(plan.merging());
        let review = v.review_tag_canvases(&plan).unwrap();
        assert!(v.apply_tag_rename(&plan, false, &review, 0).is_err());
        fs::write(&other, "#Root").unwrap();
        assert!(v.apply_tag_rename(&plan, true, &review, 0).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), body);
        fs::write(&other, "#Parent").unwrap();
        v.apply_tag_rename(&plan, true, &review, 0).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), expected);
        assert!(v.pending_tag_rename().unwrap().is_none());
        let dir = v.state_dir("tag-rename", &v.root).unwrap();
        preferences::store(&dir, &None, &Some(plan.clone())).unwrap();
        v.recover_tag_rename(&plan, &review, 0).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), body);
        assert_eq!(fs::read_to_string(&other).unwrap(), "#Parent");
    }

    #[test]
    fn mixed_canvas_rename_requires_review_and_restores_escaped_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.canvas");
        let note = dir.path().join("B.md");
        let raw = concat!(
            "\u{feff}",
            r##"{"nodes":[{"id":"a","x":0,"y":0,"width":200,"height":120,"type":"text","text":"\ud83d\udc1f\r\n\u0023Old/Leaf #Old \"tail\"","plugin":{"value":"#Old"}},"##,
            "\r\n",
            r##"{"id":"b","x":0,"y":0,"width":400,"height":300,"type":"group","label":"#old"}],"edges":[{"id":"e","fromNode":"a","toNode":"b","label":"#OLD"}]}"##
        );
        fs::write(&path, raw).unwrap();
        fs::write(&note, "#Old\r\n").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let plan = v.plan_tag_rename("Old", "Parent", || false).unwrap();
        let review = v.review_tag_canvases(&plan).unwrap();
        let n = review.pages().len();
        assert!(n > 0);
        let other_plan = v.plan_tag_rename("Old", "New", || false).unwrap();
        assert!(v.apply_tag_rename(&other_plan, false, &review, n).is_err());
        let external = raw.replace("plugin", "changed");
        fs::write(&path, &external).unwrap();
        assert!(v.apply_tag_rename(&plan, false, &review, n).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), external);
        fs::write(&path, raw).unwrap();
        assert!(v.apply_tag_rename(&plan, false, &review, n - 1).is_err());
        assert_eq!(fs::read_to_string(&note).unwrap(), "#Old\r\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        v.apply_tag_rename(&plan, false, &review, n).unwrap();
        let expected = raw
            .replace(r"\u0023Old/Leaf #Old", "#Parent/Leaf #Parent")
            .replace("#old", "#Parent")
            .replace("#OLD", "#Parent");
        assert_eq!(fs::read_to_string(&path).unwrap(), expected);
        assert_eq!(fs::read_to_string(&note).unwrap(), "#Parent\r\n");
        let state = v.state_dir("tag-rename", &v.root).unwrap();
        preferences::store(&state, &None, &Some(plan.clone())).unwrap();
        let review = v.review_tag_canvases(&plan).unwrap();
        v.recover_tag_rename(&plan, &review, review.pages().len())
            .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        assert_eq!(fs::read_to_string(&note).unwrap(), "#Old\r\n");
    }
}
