//! A portable suggestion, never a write capability.
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub format: String,
    pub path: String,
    pub revision: String,
    pub offset: usize,
    pub before: String,
    pub after: String,
}
impl Proposal {
    pub const FORMAT: &'static str = "CheKakObs-Edit/1";
    pub fn range(&self, path: &str, rev: &str, body: &str) -> super::Result<Range<usize>> {
        if self.format != Self::FORMAT || self.path != path || self.revision != rev {
            return Err("Откройте исходную заметку и проверьте версию предложения".into());
        }
        if self.before.is_empty()
            || self.before == self.after
            || [&self.before, &self.after].iter().any(|s| {
                s.chars().count() > 4096
                    || s.chars().any(|c| {
                        matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{feff}')
                            || (c.is_control() && c != '\n' && c != '\t')
                    })
            })
        {
            return Err(
                "Проверьте размер фрагмента, управляющие символы и наличие изменений".into(),
            );
        }
        let start = body
            .char_indices()
            .nth(self.offset)
            .map(|p| p.0)
            .ok_or("Нет исходного фрагмента")?;
        if !body[start..].starts_with(&self.before) {
            return Err("Исходный фрагмент не совпадает".into());
        }
        let end = start + self.before.len();
        let marker = |s: &str| s.trim_end() == "---";
        if marker(body.lines().next().unwrap_or_default()) {
            let mut boundary = 0;
            let mut closed = false;
            for (i, line) in body.split_inclusive('\n').enumerate() {
                boundary += line.len();
                if i > 0 && (marker(line) || line.trim_end() == "...") {
                    closed = true;
                    break;
                }
            }
            if !closed || start < boundary {
                return Err("Предложения не могут менять YAML".into());
            }
        } else if !body[..start].contains('\n') {
            let first = body[..start]
                .chars()
                .chain(self.after.chars())
                .chain(body[end..].chars())
                .take_while(|c| *c != '\n')
                .collect::<String>();
            if marker(&first) {
                return Err("Предложения не могут создавать YAML".into());
            }
        }
        Ok(start..end)
    }
}
