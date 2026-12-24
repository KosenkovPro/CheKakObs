//! Manual two-way merge. No common ancestor is inferred from a digest.
use super::*;

pub struct Merge {
    path: String,
    copies: [Option<Stamp>; 2],
    local: Note,
    offset: usize,
    diff: comparison::Comparison,
    sections: Vec<std::ops::Range<usize>>,
}

impl Merge {
    pub fn sections(&self) -> usize {
        self.sections.len()
    }
    pub fn lines(&self) -> &[comparison::Line] {
        &self.diff.lines
    }
    pub fn section_lines(&self, section: Option<usize>) -> &[comparison::Line] {
        section
            .and_then(|i| self.sections.get(i))
            .map_or(self.lines(), |range| &self.lines()[range.clone()])
    }
    pub fn section_start(&self, section: usize) -> usize {
        self.sections.get(section).map_or(0, |range| {
            let context = self.lines()[range.clone()]
                .iter()
                .take_while(|line| line.block.is_none())
                .count();
            range.start + context
        })
    }
    pub fn chosen(&self, block: usize) -> bool {
        self.diff.from_disk(block)
    }
    pub fn toggle(&mut self, block: usize) {
        self.diff.toggle(block);
    }
    pub fn chosen_count(&self) -> usize {
        self.diff.chosen()
    }
    pub fn preview(&self) -> Result<String> {
        let body = self
            .diff
            .preview(&self.local.text[self.offset..])
            .ok_or("Не удалось собрать изменения")?;
        let text = format!("{}{body}", &self.local.text[..self.offset]);
        if properties::body(&text) != body
            || (self.offset == 0 && text.lines().next() == Some("---"))
            || text.starts_with('\u{feff}')
        {
            return Err("Выбор меняет границы YAML или BOM. Измените набор фрагментов".into());
        }
        self.local.encoded(&text)
    }
}

impl Pair {
    pub fn merge(&self, index: usize, values: &[Option<String>; 2]) -> Result<Merge> {
        let row = self.rows.get(index).ok_or("Нет строки")?;
        if row.attachment() || row.issue.is_some() {
            return Err("Выберите заметку Markdown".into());
        }
        let read = |i: usize| -> Result<Note> {
            let raw = values[i].as_deref().ok_or("Нужны обе версии заметки")?;
            if raw.len() > 2_000_000 || raw.lines().take(50001).count() > 50000 {
                return Err("Для выбора фрагментов нужна заметка до 2 МБ и 50 000 строк".into());
            }
            if digest(&row.copies[i]) != Some(&hash(raw.as_bytes())) {
                return Err("Обновите сравнение".into());
            }
            Vault::decode_note(&row.path, raw, String::new())
        };
        let local = read(0)?;
        let peer = read(1)?;
        if local.bom != peer.bom || local.crlf != peer.crlf {
            return Err(
                "BOM или окончания строк различаются. Выберите целую версию или сохраните обе"
                    .into(),
            );
        }
        let a = properties::body(&local.text);
        let b = properties::body(&peer.text);
        let offset = local.text.len() - a.len();
        if local.text[..offset] != peer.text[..peer.text.len() - b.len()]
            || (offset == 0 && [a, b].iter().any(|s| s.lines().next() == Some("---")))
        {
            return Err(
                "Свойства YAML различаются или не закрыты. Выберите целую версию или сохраните обе"
                    .into(),
            );
        }
        let mut diff = comparison::compare(b, a);
        // Keep displayed line numbers aligned with the actual files, including YAML.
        let skip = local.text[..offset].lines().count();
        let mut sections: Vec<std::ops::Range<usize>> = Vec::new();
        for (i, line) in diff.lines.iter_mut().enumerate() {
            line.left = line.left.map(|n| n + skip);
            line.right = line.right.map(|n| n + skip);
            if let Some(block) = line.block {
                if block == sections.len() {
                    sections.push(i..i + 1);
                } else {
                    sections[block].end = i + 1;
                }
            }
        }
        // Keep up to three lines of unchanged context, without adjacent changes.
        for range in &mut sections {
            for _ in 0..3 {
                if range.start > 0 && diff.lines[range.start - 1].block.is_none() {
                    range.start -= 1;
                }
                if range.end < diff.lines.len() && diff.lines[range.end].block.is_none() {
                    range.end += 1;
                }
            }
        }
        Ok(Merge {
            sections,
            path: row.path.clone(),
            copies: row.copies.clone(),
            local,
            offset,
            diff,
        })
    }

    pub fn stage_merge(&mut self, index: usize, merge: &Merge) -> Result<()> {
        let row = self.rows.get_mut(index).ok_or("Нет строки")?;
        if row.path != merge.path
            || row.copies != merge.copies
            || row.issue.is_some()
            || row.attachment()
        {
            return Err("Обновите сравнение".into());
        }
        let data = merge.preview()?;
        let expected = hash(data.as_bytes());
        row.keep = None;
        row.choice = row.copies.iter().position(|c| digest(c) == Some(&expected));
        row.merged = row.choice.is_none().then_some(data);
        Ok(())
    }

    pub(super) fn write_merge(trees: &[Vault; 2], row: &Row, data: &str) -> Result<String> {
        let path = &row.path;
        let expected = hash(data.as_bytes());
        for (i, v) in trees.iter().enumerate() {
            Self::verified(v, row, i)?;
        }
        for (i, v) in trees.iter().enumerate() {
            if i == 1 && digest(&stamp(&trees[0], path)?) != Some(&expected) {
                return Err(format!("Местная версия изменилась · {path}"));
            }
            if has_draft(v, path)? || v.root.canonicalize().map_err(err)? != v.root {
                return Err(format!("Проверьте папку и черновики · {path}"));
            }
            let old = row.copies[i].as_ref().ok_or("Нет версии")?;
            v.save_checked(path, &old.rev, |_| Ok(data.to_owned()))?;
        }
        for v in trees {
            if digest(&stamp(v, path)?) != Some(&expected) {
                return Err(format!("Проверьте результат объединения · {path}"));
            }
        }
        Ok(expected)
    }
}
