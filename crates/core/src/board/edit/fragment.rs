use super::*;
use serde_json::json;

enum Snapshot {
    Note(String),
    Base(String),
    Pdf((u64, std::time::SystemTime)),
}

pub(super) struct Fragment {
    part: String,
    snapshot: Option<Snapshot>,
    result: Option<Value>,
}

pub(super) fn note_bytes(v: &Vault, path: &str) -> Result<Vec<u8>> {
    if !v.paths.contains(path) {
        return Err("Исходная заметка недоступна".into());
    }
    v.structured_bytes(path, 4 << 20, "Заметка больше 4 МиБ")
}

pub(super) fn read_note_bytes(file: &fs::File) -> Result<Vec<u8>> {
    const LIMIT: u64 = 4 * 1024 * 1024;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).map_err(err)?;
    if bytes.len() as u64 > LIMIT {
        return Err("Заметка больше 4 МиБ".into());
    }
    Ok(bytes)
}

impl Fragment {
    fn resolve(
        &mut self,
        v: &Vault,
        path: &str,
        count: impl FnOnce(&[u8]) -> Result<u32>,
    ) -> Result<Value> {
        let part = &self.part;
        if v.paths.contains(path) {
            let bytes = note_bytes(v, path)?;
            self.snapshot = Some(Snapshot::Note(v.revision(path, &bytes)));
            let note = Vault::decode_note(
                path,
                std::str::from_utf8(&bytes).map_err(err)?,
                String::new(),
            )?;
            let rows =
                match crate::resolve_fragment(&note.text, part).into_range(crate::UiLanguage::Ru) {
                    Ok(rows) => rows,
                    Err(reason) => {
                        return Ok(json!({"kind":"markdown","status":"missing","message":reason}));
                    }
                };
            let excerpt = note
                .text
                .lines()
                .skip(rows.start)
                .take(rows.len())
                .find(|s| !s.trim().is_empty())
                .unwrap_or_default()
                .trim()
                .chars()
                .take(180)
                .collect::<String>();
            Ok(
                json!({"kind":"markdown","status":"found","firstLine":rows.start+1,"lastLine":rows.end,
            "excerpt":excerpt,"message":format!("Строки {}–{} · {excerpt}",rows.start+1,rows.end)}),
            )
        } else if v.is_base(path) {
            let source = v.read_definition(path)?;
            self.snapshot = Some(Snapshot::Base(v.revision(path, source.as_bytes())));
            let name = crate::bases::view_fragment(part)?.ok_or("Нет имени представления")?;
            let index = match Vault::named_views(&source, &name)?.as_slice() {
                [index] => *index,
                [] => {
                    return Ok(
                        json!({"kind":"base","status":"missing","view":name,"message":"Представление не найдено"}),
                    );
                }
                _ => {
                    return Ok(
                        json!({"kind":"base","status":"ambiguous","view":name,"message":"Несколько представлений с таким именем"}),
                    );
                }
            };
            Ok(
                json!({"kind":"base","status":"found","view":name,"index":index,
            "message":format!("Представление {} · {name}",index+1)}),
            )
        } else if v.local_media(path) == Some(crate::LocalMedia::Pdf) {
            let page = crate::PdfTarget::new(path.to_owned()).fragment(part)?.page;
            let stamp = v.pdf_stamp(path).ok_or("PDF недоступен")?;
            let bytes = v.pdf_bytes(path)?;
            let pages = count(&bytes)?;
            if v.pdf_stamp(path) != Some(stamp) {
                return Err("Документ изменился".into());
            }
            self.snapshot = Some(Snapshot::Pdf(stamp));
            let (status, message) = if page <= pages {
                ("found", format!("Страница PDF · {page} из {pages}"))
            } else {
                (
                    "missing",
                    format!("Нет страницы {page} · в PDF страниц {pages}"),
                )
            };
            Ok(json!({"kind":"pdf","status":status,"page":page,"pages":pages,"message":message}))
        } else {
            Err("Проверка фрагмента недоступна".into())
        }
    }
}

impl CardPlan {
    pub(super) fn file_target(&mut self, path: &str, part: &str) {
        self.target_file = Some(path.into());
        if !part.is_empty() {
            self.fragment = Some(Fragment {
                part: part.into(),
                snapshot: None,
                result: None,
            });
        }
    }

    pub fn has_fragment(&self) -> bool {
        self.fragment.is_some()
    }

    /// Resolve saved content only. Broken links can still be intentional.
    pub fn inspect_fragment(&mut self, v: &Vault, count: impl FnOnce(&[u8]) -> Result<u32>) {
        if let (Some(fragment), Some(path)) = (&mut self.fragment, &self.target_file) {
            fragment.snapshot = None;
            let mut result = fragment.resolve(v, path, count).unwrap_or_else(|message| {
                let message = message.chars().take(320).collect::<String>();
                json!({"status":"unverified","message":message})
            });
            result["file"] = json!(path);
            result["subpath"] = json!(fragment.part);
            fragment.result = Some(result);
        }
    }

    /// Revision actually read by inspect_fragment, without a second filesystem read.
    pub fn fragment_revision(&self) -> Option<&str> {
        match self.fragment.as_ref()?.snapshot.as_ref()? {
            Snapshot::Note(rev) | Snapshot::Base(rev) => Some(rev),
            Snapshot::Pdf(_) => None,
        }
    }

    pub fn fragment_review(&self) -> Option<&Value> {
        self.fragment.as_ref()?.result.as_ref()
    }

    pub(super) fn check_fragment_snapshot(&self, v: &Vault, file: &str) -> Result<()> {
        let Some(fragment) = &self.fragment else {
            return Ok(());
        };
        let stale = match &fragment.snapshot {
            Some(Snapshot::Base(rev)) => v.base_changed(file, rev),
            Some(Snapshot::Note(rev)) => note_bytes(v, file)
                .ok()
                .is_none_or(|bytes| v.revision(file, &bytes) != *rev),
            Some(Snapshot::Pdf(stamp)) => v.pdf_stamp(file) != Some(*stamp),
            None => false,
        };
        if stale {
            return Err(
                "Файл карточки изменился. Вернитесь к редактированию и проверьте фрагмент заново."
                    .into(),
            );
        }
        Ok(())
    }
}

use std::ops::Range;

pub struct CanvasFragmentIndex {
    blocks: bool,
    rows: Vec<(String, String, Option<Range<usize>>)>,
}

pub struct CanvasFragment {
    pub subpath: String,
    pub label: String,
    pub lines: Option<Range<usize>>,
    pub mark: Option<Range<usize>>,
}

impl CanvasFragmentIndex {
    pub fn filter(&self, input: &str) -> Vec<CanvasFragment> {
        use crate::suggest::{block_hit, block_label, block_query};
        let raw = input.trim().trim_start_matches('#');
        let raw = if self.blocks {
            raw.trim_start_matches('^')
        } else {
            raw
        };
        let needle = block_query(raw);
        let limit = 140.max(needle.chars().count() + 12);
        let mut matches = Vec::new();
        let mut exact = Vec::new();
        for (part, text, lines) in &self.rows {
            let label = if self.blocks {
                let Some(label) = block_label(text, &part[1..], &needle, limit) else {
                    continue;
                };
                label
            } else {
                if !needle.is_empty()
                    && !block_query(part).contains(&needle)
                    && !block_query(text).contains(&needle)
                {
                    continue;
                }
                text.clone()
            };
            let hit = CanvasFragment {
                subpath: part.clone(),
                mark: block_hit(&label, &needle),
                label,
                lines: lines.clone(),
            };
            if !needle.is_empty()
                && (part == input.trim() || (self.blocks && part[2..].eq_ignore_ascii_case(raw)))
            {
                exact.push(hit);
            } else {
                matches.push(hit);
            }
        }
        exact.extend(matches);
        exact
    }
}

impl Vault {
    /// Use the same encoded heading trails and block IDs as the link completer.
    pub fn canvas_fragments(
        &self,
        file: &str,
        blocks: bool,
    ) -> Result<(String, Vec<(String, String)>)> {
        let (revision, index) = self.canvas_fragment_index(file, blocks)?;
        Ok((
            revision,
            index
                .filter("")
                .into_iter()
                .map(|r| (r.subpath, r.label))
                .collect(),
        ))
    }

    pub fn canvas_fragment_index(
        &self,
        file: &str,
        blocks: bool,
    ) -> Result<(String, CanvasFragmentIndex)> {
        if self.is_base(file) {
            if blocks {
                return Err("В Bases доступны только представления".into());
            }
            let raw = self.read_definition(file)?;
            let names = Self::view_names(&raw)?;
            let mut counts = std::collections::HashMap::new();
            for name in names.iter().flatten() {
                *counts.entry(name).or_insert(0usize) += 1;
            }
            let mut rows = Vec::new();
            for name in names.iter().flatten() {
                if counts[name] != 1 || name.trim().is_empty() || name.chars().any(char::is_control)
                {
                    continue;
                }
                let part = format!("#{}", crate::link_format::encode_url(name));
                if part.chars().count() <= 4096 {
                    rows.push((part, name.clone(), None));
                }
            }
            return Ok((
                self.revision(file, raw.as_bytes()),
                CanvasFragmentIndex { blocks, rows },
            ));
        }
        let bytes = note_bytes(self, file)?;
        if bytes.len() > 256 * 1024 {
            return Err("Список доступен для заметок до 256 КиБ. Введите фрагмент вручную.".into());
        }
        let note = Self::decode_note(
            file,
            std::str::from_utf8(&bytes).map_err(err)?,
            self.revision(file, &bytes),
        )?;
        // Resolving duplicate heading trails can require a scan for each candidate.
        if !blocks && crate::references::outline(&note.text).len() > 2048 {
            return Err("Больше 2048 заголовков. Введите фрагмент вручную.".into());
        }
        let mut rows: Vec<_> = if blocks {
            crate::suggest::block_sources(&note.text)
                .into_iter()
                .map(|(id, body, range)| (format!("#{id}"), body, Some(range)))
                .collect()
        } else {
            crate::suggest::fragments(&note.text, false, "")
                .into_iter()
                .map(|(part, label, range)| (part, label, Some(range)))
                .collect()
        };
        rows.retain(|(part, _, _)| {
            part.chars().count() <= 4096 && !part.chars().any(char::is_control)
        });
        Ok((note.rev, CanvasFragmentIndex { blocks, rows }))
    }
}
