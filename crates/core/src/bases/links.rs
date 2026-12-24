use super::{Read, Result, Vault, err, fs};

/// Link captions are removed before decoding, so encoded delimiters stay in the title.
pub fn view_fragment(link: &str) -> Result<Option<String>> {
    let Some((_, part)) = crate::references::address(link).split_once('#') else {
        return Ok(None);
    };
    let part = part.trim();
    if part.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        percent_encoding::percent_decode_str(part)
            .decode_utf8()
            .map_err(err)?
            .into_owned(),
    ))
}

#[derive(Default, Debug)]
pub struct ViewLinks {
    pub count: usize,
    pub ambiguous: usize,
    pub unqualified: usize,
    pub skipped: usize,
    pub locations: Vec<String>,
}
impl ViewLinks {
    fn record(
        &mut self,
        path: &str,
        node: Option<&str>,
        line: usize,
        ambiguous: bool,
        unqualified: bool,
    ) {
        if ambiguous {
            self.ambiguous += 1
        } else if unqualified {
            self.unqualified += 1
        } else {
            self.count += 1
        }
        if self.locations.len() < 100 {
            let card = node
                .map(|id| format!(" · карточка {id}"))
                .unwrap_or_default();
            let row = if line == 0 {
                String::new()
            } else {
                format!(" · строка {line}")
            };
            let flag = if ambiguous {
                " · неоднозначный путь"
            } else if unqualified {
                " · без имени представления"
            } else {
                ""
            };
            self.locations.push(format!("{path}{card}{row}{flag}"))
        }
    }
}

impl Vault {
    /// Scan saved sources only. Canvas file nodes use vault-relative paths,
    /// while wiki and Markdown targets use the same resolver as navigation.
    pub fn base_view_links(
        &self,
        path: &str,
        name: &str,
        cancel: impl Fn() -> bool,
    ) -> Result<ViewLinks> {
        self.base_view_references(path, name, false, cancel)
    }

    pub fn base_view_references(
        &self,
        path: &str,
        name: &str,
        include_default: bool,
        cancel: impl Fn() -> bool,
    ) -> Result<ViewLinks> {
        use crate::board::Kind;
        if !self.is_base(path) {
            return Err("Нет такой базы".into());
        }
        let mut report = ViewLinks::default();
        let scan = |report: &mut ViewLinks, from: &str, node: Option<&str>, text: &str| {
            if !include_default && !text.contains('#') {
                return;
            }
            let mut last = 0;
            let mut line = 1;
            let defined = crate::defined_links::Defined::parse(text);
            let visible = crate::references::mask_code(text);
            for (_, pos, raw) in defined.merge(text, &visible, true) {
                let unqualified = match view_fragment(raw) {
                    Ok(Some(fragment)) if fragment == name => false,
                    Ok(None) if include_default => true,
                    _ => continue,
                };
                let ambiguous = match self.base_target(from, raw) {
                    Some(Ok(p)) if p == path => false,
                    Some(Err(_)) => {
                        let leaf = crate::references::path_part(raw).trim();
                        if !path.rsplit('/').next().is_some_and(|p| {
                            p == leaf
                                || percent_encoding::percent_decode_str(leaf)
                                    .decode_utf8()
                                    .is_ok_and(|s| s == p)
                        }) {
                            continue;
                        }
                        true
                    }
                    _ => continue,
                };
                line += text[last..pos].bytes().filter(|b| *b == b'\n').count();
                last = pos;
                report.record(from, node, line, ambiguous, unqualified)
            }
        };
        for from in &self.paths {
            if cancel() {
                return Err("Поиск отменён".into());
            }
            let mut text = String::new();
            let read = self
                .checked(from)
                .and_then(|p| fs::File::open(p).map_err(err))
                .and_then(|f| f.take(8_388_609).read_to_string(&mut text).map_err(err));
            if read.is_err() || text.len() > 8_388_608 || text.contains('\0') {
                report.skipped += 1;
                continue;
            }
            scan(&mut report, from, None, text.trim_start_matches('\u{feff}'))
        }
        for from in &self.canvases {
            if cancel() {
                return Err("Поиск отменён".into());
            }
            let Ok(board) = self.board(from) else {
                report.skipped += 1;
                continue;
            };
            for node in board.nodes {
                match node.kind {
                    Kind::File { file, subpath } if file == path => {
                        match view_fragment(subpath.as_deref().unwrap_or_default()) {
                            Ok(Some(fragment)) if fragment == name => {
                                report.record(from, Some(&node.id), 0, false, false)
                            }
                            Ok(None) if include_default => {
                                report.record(from, Some(&node.id), 0, false, true)
                            }
                            _ => (),
                        }
                    }
                    Kind::Text { text } => scan(&mut report, from, Some(&node.id), &text),
                    _ => {}
                }
            }
        }
        Ok(report)
    }
}
