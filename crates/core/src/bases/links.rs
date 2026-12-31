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

/// Coordinates identify the saved destination, not a clickable use of a
/// reference definition. Canvas text offsets refer to decoded node text.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewLinkHit {
    pub path: String,
    pub revision: String,
    pub kind: &'static str,
    pub node: Option<String>,
    pub line: Option<usize>,
    pub byte_column: Option<usize>,
    pub byte_length: Option<usize>,
    pub excerpt: String,
    pub ambiguous: bool,
    pub unqualified: bool,
}

struct Address<'a> {
    text: &'a str,
    start: usize,
    length: usize,
    column: usize,
}

impl Address<'_> {
    fn excerpt(&self) -> String {
        let before = &self.text[..self.start];
        let left = before
            .char_indices()
            .rev()
            .take(36)
            .take_while(|(_, c)| !matches!(c, '\n' | '\r'))
            .last()
            .map_or(self.start, |(at, _)| at);
        let mut out = String::new();
        if left > 0 && !before[..left].ends_with(['\n', '\r']) {
            out.push('…');
        }
        let mut chars = self.text[left..]
            .chars()
            .take_while(|c| !matches!(c, '\r' | '\n'));
        out.extend(
            chars
                .by_ref()
                .take(180)
                .map(|c| if c.is_control() { ' ' } else { c }),
        );
        if chars.next().is_some() {
            out.push('…');
        }
        out
    }
}

#[derive(Default, Debug, serde::Serialize)]
pub struct ViewLinks {
    pub count: usize,
    pub ambiguous: usize,
    pub unqualified: usize,
    pub skipped: usize,
    pub locations: Vec<String>,
    pub hits: Vec<ViewLinkHit>,
}
fn location_label(
    path: &str,
    node: Option<&str>,
    line: usize,
    ambiguous: bool,
    unqualified: bool,
    lang: crate::UiLanguage,
) -> String {
    use std::fmt::Write;
    let mut label = path.to_owned();
    if let Some(id) = node {
        let _ = write!(label, " · {} {id}", lang.text("карточка", "card"));
    }
    if line > 0 {
        let _ = write!(label, " · {} {line}", lang.text("строка", "line"));
    }
    if ambiguous {
        label.push_str(lang.text(" · неоднозначный путь", " · ambiguous path"));
    } else if unqualified {
        label.push_str(lang.text(" · без имени представления", " · no view name"));
    }
    label
}

impl ViewLinks {
    pub fn display_locations_in(
        &self,
        lang: crate::UiLanguage,
    ) -> impl Iterator<Item = String> + '_ {
        self.hits.iter().map(move |hit| {
            let mut label = location_label(
                &hit.path,
                hit.node.as_deref(),
                hit.line.unwrap_or_default(),
                hit.ambiguous,
                hit.unqualified,
                lang,
            );
            if let Some(column) = hit.byte_column {
                use std::fmt::Write;
                let _ = write!(
                    label,
                    " · {} {column} {}\n    {}",
                    lang.text("смещение", "offset"),
                    lang.text("Б", "bytes"),
                    hit.excerpt
                );
            }
            label
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep the document snapshot, target coordinates and edit parameters separate in the Bases API"
    )]
    fn record(
        &mut self,
        path: &str,
        node: Option<&str>,
        line: usize,
        revision: &str,
        address: Option<Address<'_>>,
        ambiguous: bool,
        unqualified: bool,
        remaining: &std::cell::Cell<usize>,
    ) {
        if ambiguous {
            self.ambiguous += 1
        } else if unqualified {
            self.unqualified += 1
        } else {
            self.count += 1
        }
        // The same Canvas node ID can occur in many references. Bound display
        // text across all targets, while counting every matching occurrence.
        if self.locations.len() < 100 && path.len() + node.map_or(0, str::len) <= remaining.get() {
            let location = location_label(
                path,
                node,
                line,
                ambiguous,
                unqualified,
                crate::UiLanguage::Ru,
            );
            let excerpt = address.as_ref().map(Address::excerpt).unwrap_or_default();
            let cost = location.len()
                + path.len()
                + node.map_or(0, str::len)
                + revision.len()
                + excerpt.len()
                + 192;
            if let Some(left) = remaining.get().checked_sub(cost) {
                remaining.set(left);
                self.locations.push(location);
                self.hits.push(ViewLinkHit {
                    path: path.to_owned(),
                    revision: revision.to_owned(),
                    kind: match (node, &address) {
                        (None, _) => "markdown",
                        (Some(_), Some(_)) => "canvasText",
                        (Some(_), None) => "canvasFile",
                    },
                    node: node.map(str::to_owned),
                    line: (line != 0).then_some(line),
                    byte_column: address.as_ref().map(|a| a.column),
                    byte_length: address.as_ref().map(|a| a.length),
                    excerpt,
                    ambiguous,
                    unqualified,
                });
            }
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
        let mut report = ViewLinks::default();
        report.skipped = self.scan_base_sources(
            path,
            include_default,
            |fragment| match fragment {
                Some(f) if f == name => Some(0),
                None if include_default => Some(0),
                _ => None,
            },
            std::slice::from_mut(&mut report),
            cancel,
        )?;
        Ok(report)
    }

    pub(super) fn scan_base_sources(
        &self,
        path: &str,
        include_default: bool,
        select: impl Fn(Option<&str>) -> Option<usize>,
        reports: &mut [ViewLinks],
        cancel: impl Fn() -> bool,
    ) -> Result<usize> {
        use crate::board::Kind;
        if !self.is_base(path) {
            return Err("Нет такой базы".into());
        }
        let mut skipped = 0;
        let remaining = std::cell::Cell::new(1_048_576usize);
        let scan = |reports: &mut [ViewLinks],
                    from: &str,
                    node: Option<&str>,
                    source: &str,
                    board_revision: Option<&str>|
         -> Result<()> {
            let text = if node.is_none() {
                source.trim_start_matches('\u{feff}')
            } else {
                source
            };
            let revision = std::cell::OnceCell::new();
            if !include_default && !text.contains('#') {
                return Ok(());
            }
            let mut last = 0;
            let mut line = 1;
            let mut line_start = 0;
            let defined = crate::defined_links::Defined::parse(text);
            let visible = crate::references::mask_code(text);
            for (_, pos, raw) in defined.merge(text, &visible, true) {
                if cancel() {
                    return Err("Поиск отменён".into());
                }
                let Ok(fragment) = view_fragment(raw) else {
                    continue;
                };
                let Some(index) = select(fragment.as_deref()) else {
                    continue;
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
                for (offset, _) in text[last..pos].match_indices('\n') {
                    line += 1;
                    line_start = last + offset + 1;
                }
                last = pos;
                let rev = board_revision.unwrap_or_else(|| {
                    revision
                        .get_or_init(|| self.revision(from, source.as_bytes()))
                        .as_str()
                });
                reports[index].record(
                    from,
                    node,
                    line,
                    rev,
                    Some(Address {
                        text,
                        start: pos,
                        length: raw.len(),
                        column: pos - line_start,
                    }),
                    ambiguous,
                    fragment.is_none(),
                    &remaining,
                )
            }
            Ok(())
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
                skipped += 1;
                continue;
            }
            scan(reports, from, None, &text, None)?;
        }
        for from in &self.canvases {
            if cancel() {
                return Err("Поиск отменён".into());
            }
            let Ok(board) = self.board(from) else {
                skipped += 1;
                continue;
            };
            let revision = board.file_revision().to_owned();
            for node in board.nodes {
                if cancel() {
                    return Err("Поиск отменён".into());
                }
                match node.kind {
                    Kind::File { file, subpath } if file == path => {
                        if let Ok(fragment) = view_fragment(subpath.as_deref().unwrap_or_default())
                            && let Some(index) = select(fragment.as_deref())
                        {
                            reports[index].record(
                                from,
                                Some(&node.id),
                                0,
                                &revision,
                                None,
                                false,
                                fragment.is_none(),
                                &remaining,
                            )
                        }
                    }
                    Kind::Text { text } => {
                        scan(reports, from, Some(&node.id), &text, Some(&revision))?
                    }
                    _ => {}
                }
            }
        }
        Ok(skipped)
    }
}

#[derive(serde::Serialize)]
pub struct RestoreLinks {
    pub skipped: usize,
    pub targets: Vec<RestoreTarget>,
}

#[derive(serde::Serialize)]
pub struct RestoreTarget {
    pub name: Option<String>,
    pub reason: &'static str,
    pub links: ViewLinks,
}

impl RestoreLinks {
    pub fn summary(&self) -> String {
        self.summary_in(crate::UiLanguage::Ru)
    }
    pub fn summary_in(&self, lang: crate::UiLanguage) -> String {
        use std::fmt::Write;
        let mut out = String::from(lang.text(
            "Ссылки в сохранённых заметках и на холстах",
            "Links in saved notes and canvases",
        ));
        if self.targets.is_empty() {
            out.push_str(lang.text(
                " · имена и первое представление сохранены",
                " · names and first view unchanged",
            ));
        }
        if self.skipped != 0 {
            let _ = write!(
                out,
                " · {} {}",
                lang.text("не удалось проверить файлов", "files skipped"),
                self.skipped
            );
        }
        for t in &self.targets {
            let label = match t.reason {
                "removed" => lang.text("представление будет удалено", "view will be deleted"),
                "renamed" => lang.text("имя представления изменится", "view will be renamed"),
                "duplicate" => lang.text("имя станет неоднозначным", "name will become ambiguous"),
                _ => lang.text("первое представление изменится", "first view will change"),
            };
            let name = t
                .name
                .as_deref()
                .unwrap_or(lang.text("Ссылки без имени", "Links without a view name"));
            let r = &t.links;
            let direct = r.count + r.unqualified;
            let _ = write!(
                out,
                "\n\n{name} · {label} · {} {direct}",
                lang.text("ссылок", "links")
            );
            if r.ambiguous > 0 {
                let _ = write!(
                    out,
                    " · {} {}",
                    lang.text("неоднозначных путей", "ambiguous paths"),
                    r.ambiguous
                );
            }
            for location in r.display_locations_in(lang) {
                let _ = write!(out, "\n{location}");
            }
            if r.locations.len() < direct + r.ambiguous {
                let _ = write!(
                    out,
                    "\n{} {}",
                    lang.text("Показано адресов", "Locations shown"),
                    r.locations.len()
                );
            }
        }
        out
    }
}
