//! Extension members are opaque JSON. Compare their original bytes (including
//! key spelling and colon spacing), not normalized serde_json values.
use super::*;
use std::ops::Range;
use std::sync::Arc;

pub(super) struct Field<'a> {
    pub label: String,
    pub owner: Option<(usize, usize)>,
    pub id: Option<Arc<str>>,
    pub key: String,
    pub member: &'a str,
}

impl Field<'_> {
    pub(super) fn identity(&self) -> (Option<usize>, Option<&str>, &str) {
        (
            self.owner.map(|(group, _)| group),
            self.id.as_deref(),
            &self.key,
        )
    }

    fn same_owner(&self, other: &Self) -> bool {
        self.owner.map(|(group, _)| group) == other.owner.map(|(group, _)| group)
            && self.id == other.id
    }

    pub(super) fn describe(&self, action: &str) -> String {
        let owner = self
            .id
            .as_ref()
            .map(|id| {
                let end = id.floor_char_boundary(96);
                let tail = if end < id.len() { "…" } else { "" };
                format!(" · ID {:?}{tail}", &id[..end])
            })
            .unwrap_or_default();
        format!("{action} · {}{owner} · {}", self.label, self.member)
    }
}

impl Cursor<'_> {
    // All supported patches preserve the relative order of extensions. An
    // object deletion is authorized only by an exact whole-object splice.
    pub(super) fn check_fields(
        &self,
        after: &Cursor<'_>,
        removed: &HashSet<(usize, usize)>,
    ) -> Result<(Vec<String>, usize, usize)> {
        let mut copied = Vec::new();
        let mut expected = std::collections::HashMap::new();
        for (&(group, destination), fields) in &self.copies {
            for (key, member) in fields {
                expected.insert((group, destination, key.as_str()), member.as_str());
            }
        }
        let mut originals = Vec::new();
        for field in &after.extra {
            if let Some((group, index)) = field.owner
                && self.copies.contains_key(&(group, index))
            {
                if expected.remove(&(group, index, field.key.as_str())) != Some(field.member) {
                    return Err("Не удалось скопировать дополнительное поле без изменений".into());
                }
                copied.push(field.describe("Скопируется"));
            } else {
                originals.push(field);
            }
        }
        if !expected.is_empty() {
            return Err("Потеряно дополнительное поле копии".into());
        }
        let mut next = originals.into_iter();
        let mut retained = Vec::new();
        let mut lost = Vec::new();
        for field in &self.extra {
            if field.owner.is_some_and(|key| removed.contains(&key)) {
                lost.push(field.describe("Удалится"));
                continue;
            }
            if !next
                .next()
                .is_some_and(|new| field.same_owner(new) && field.member == new.member)
            {
                return Err(format!(
                    "Не удалось сохранить дополнительное поле · {}",
                    field.label
                ));
            }
            retained.push(field.describe("Сохранится"));
        }
        if next.next().is_some() {
            return Err("Обнаружены незапланированные дополнительные поля холста".into());
        }
        let count = lost.len();
        let copies = copied.len();
        lost.extend(retained);
        lost.extend(copied);
        Ok((lost, count, copies))
    }

    pub(super) fn removed_owners(
        &self,
        edits: &[(Range<usize>, String)],
    ) -> HashSet<(usize, usize)> {
        if self.collection != "objects" {
            return HashSet::new();
        }
        let deleted: HashSet<_> = edits
            .iter()
            .filter(|(_, value)| value.is_empty())
            .map(|(r, _)| r.clone())
            .collect();
        let mut gone = HashSet::new();
        for (group, items) in self.objects.iter().enumerate() {
            for (pos, span) in items.iter().enumerate() {
                if deleted.contains(span) {
                    gone.insert((group, pos));
                }
            }
        }
        gone
    }
}

// Keep page boundaries with the immutable plan. Even a single extension
// value can span most of the canvas. Never split inside a UTF-8 character.
pub(super) type Page = Vec<(usize, Range<usize>)>;

pub(super) fn pages(lines: &[String]) -> Vec<Page> {
    const BYTES: usize = 4096;
    const ROWS: usize = 24;
    let mut result = Vec::new();
    let mut page = Page::new();
    let mut used = 0;
    for (index, line) in lines.iter().enumerate() {
        let mut start = 0;
        while start < line.len() {
            if !page.is_empty() && (page.len() >= ROWS || used + line.len() - start > BYTES) {
                result.push(std::mem::take(&mut page));
                used = 0;
            }
            let end = line.floor_char_boundary((start + BYTES).min(line.len()));
            page.push((index, start..end));
            used += end - start;
            start = end;
        }
    }
    if !page.is_empty() {
        result.push(page);
    }
    result
}

#[cfg(test)]
#[test]
fn extension_pages_are_bounded_and_lossless() {
    let mut lines = vec!["a".to_owned(); 25];
    lines.push(format!("{}{}", "я".repeat(2047), "📝".repeat(2050)));
    lines.push("end".into());
    let mut joined = vec![String::new(); lines.len()];
    for page in pages(&lines) {
        assert!((1..=24).contains(&page.len()));
        assert!(page.iter().map(|(_, r)| r.len()).sum::<usize>() <= 4096);
        for (i, range) in page {
            assert_eq!(joined[i].len(), range.start);
            joined[i].push_str(&lines[i][range]);
        }
    }
    assert_eq!(lines, joined);
}
