use super::{File, Result, Value};
use crate::references::{address, path_part};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Links {
    bytes: usize,
    ordered: Vec<String>,
    path_lengths: Vec<usize>,
    paths: BTreeSet<String>,
    addresses: BTreeSet<(String, usize)>,
}

impl Links {
    pub(super) fn has_address(&self, path: &str, part: &str) -> bool {
        if part.is_empty() {
            return self.paths.contains(path);
        }
        self.addresses
            .contains(&(format!("{path}{part}"), path.len()))
    }

    pub(super) fn has_target(&self, file: &File<'_>, query: &str) -> bool {
        if self.ordered.is_empty() {
            return false;
        }
        if self.paths.contains(query)
            || self
                .addresses
                .range((query.to_owned(), 0)..)
                .next()
                .is_some_and(|(raw, _)| raw == query)
        {
            return true;
        }
        file.target(query)
            .is_some_and(|(path, full)| self.has_address(&path, &full[path.len()..]))
    }
    pub(super) fn targets(&self) -> impl Iterator<Item = &str> {
        self.paths.iter().map(String::as_str)
    }

    pub(super) fn cost(&self) -> usize {
        self.bytes * 3 + self.ordered.len() * 192
    }

    fn insert(&mut self, path: String, full: String) -> Result<()> {
        if self.addresses.insert((full.clone(), path.len())) {
            self.bytes += full.len();
            if self.bytes > 1_048_576 || self.ordered.len() >= 16384 {
                return Err("Слишком много исходящих ссылок".into());
            }
            self.path_lengths.push(path.len());
            self.paths.insert(path);
            self.ordered.push(full);
        }
        Ok(())
    }

    pub(super) fn destinations(&self) -> impl Iterator<Item = (&str, &str)> {
        self.ordered
            .iter()
            .zip(&self.path_lengths)
            .map(|(raw, &len)| raw.split_at(len))
    }

    pub(super) fn value(&self) -> Value {
        Value::Array(
            self.destinations()
                .map(|(p, f)| super::computed::indexed(p, f))
                .collect(),
        )
    }
}

impl File<'_> {
    pub(super) fn target(&self, raw: &str) -> Option<(String, String)> {
        let raw = raw.trim();
        let raw = raw
            .strip_prefix("[[")
            .and_then(|s| s.strip_suffix("]]"))
            .unwrap_or(raw);
        let path = path_part(raw);
        if raw.is_empty() || path.contains(':') || path.starts_with("//") {
            return None;
        }
        let target = self
            .vault
            .resolve(self.path, raw)
            .or_else(|| {
                self.vault
                    .attachment_target(self.path, path)
                    .and_then(Result::ok)
            })
            .unwrap_or_else(|| path.to_owned());
        if target.is_empty() {
            return None;
        }
        let full = format!("{target}{}", &address(raw)[path.len()..]);
        Some((target, full))
    }

    pub(super) fn has_link(&self, query: &str) -> bool {
        self.links.has_target(self, query)
    }

    pub(super) fn add_link(&mut self, raw: &str) -> Result<()> {
        if let Some((path, full)) = self.target(raw) {
            self.links.insert(path, full)?;
        }
        Ok(())
    }

    pub(super) fn collect_board(&mut self, board: crate::board::Board) -> Result<()> {
        use crate::board::Kind;
        for node in board.nodes {
            match node.kind {
                Kind::File { file, subpath } if !file.is_empty() => {
                    // File nodes store literal vault paths, including any '#' or '%'.
                    let full = format!("{}{}", file, subpath.as_deref().unwrap_or_default());
                    self.links.insert(file, full)?;
                }
                Kind::Text { text } => {
                    for (_, _, raw) in crate::defined_links::occurrences(&text) {
                        self.add_link(raw)?;
                    }
                }
                _ => (),
            }
        }
        Ok(())
    }

    pub(super) fn collect_links(
        &mut self,
        text: &str,
        fields: &[crate::properties::Field],
    ) -> Result<()> {
        let body = crate::properties::body(text);
        if body.len() != text.len() {
            for field in fields {
                for value in &field.values {
                    for (_, _, raw) in crate::graph::visible_links(&value.text, &value.text) {
                        self.add_link(raw)?;
                    }
                }
            }
        }
        self.collect_body(body)
    }

    pub(super) fn collect_body(&mut self, body: &str) -> Result<()> {
        for (_, _, raw) in crate::defined_links::occurrences(body) {
            self.add_link(raw)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod address_tests {
    use super::Links;

    #[test]
    fn canvas_literal_and_same_spelling_with_heading_are_distinct() {
        let mut links = Links::default();
        let raw = "Б.md#Part.md";
        links.insert(raw.into(), raw.into()).unwrap();
        assert!(!links.has_address("Б.md", "#Part.md"));
        links.insert("Б.md".into(), raw.into()).unwrap();
        links.insert("Б.md".into(), raw.into()).unwrap();
        assert!(links.has_address("Б.md", "#Part.md"));
        assert_eq!(
            links.destinations().collect::<Vec<_>>(),
            [(raw, ""), ("Б.md", "#Part.md")]
        );
    }
}
