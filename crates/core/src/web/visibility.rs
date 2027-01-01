//! Filter static HTML before indexing links or allocating resource slots.
//! Raw text is consumed separately in the tokenizer's native mode.
use html5ever::tokenizer::{Tag, TagKind};

#[derive(Default)]
pub(super) struct Visibility {
    skipped: Option<(String, usize)>,
    details: Vec<Details>,
}

enum Details {
    Open,
    Waiting,
    Summary,
    Closed,
}

fn inline_hidden(style: &str) -> bool {
    style.split(';').any(|declaration| {
        let Some((key, value)) = declaration.split_once(':') else {
            return false;
        };
        let key = key.trim();
        let value = value.split('!').next().unwrap_or_default().trim();
        key.eq_ignore_ascii_case("display") && value.eq_ignore_ascii_case("none")
            || key.eq_ignore_ascii_case("visibility")
                && (value.eq_ignore_ascii_case("hidden") || value.eq_ignore_ascii_case("collapse"))
            || key.eq_ignore_ascii_case("content-visibility")
                && value.eq_ignore_ascii_case("hidden")
    })
}

impl Visibility {
    pub(super) fn suppressed(&self) -> bool {
        self.skipped.is_some()
            || matches!(
                self.details.last(),
                Some(Details::Waiting | Details::Closed)
            )
    }

    pub(super) fn ignore(&mut self, tag: &Tag, reader: bool) -> bool {
        let name = tag.name.as_ref();
        let open = tag.kind == TagKind::StartTag;
        let empty = matches!(
            name,
            "area"
                | "base"
                | "br"
                | "col"
                | "embed"
                | "hr"
                | "img"
                | "input"
                | "link"
                | "meta"
                | "param"
                | "source"
                | "track"
                | "wbr"
        ) || tag.self_closing && matches!(name, "svg" | "math");
        if let Some((root, depth)) = &mut self.skipped {
            if root.as_str() == name {
                if !open {
                    *depth -= 1;
                    if *depth == 0 {
                        self.skipped = None;
                    }
                } else if !empty {
                    *depth += 1;
                }
            }
            return true;
        }
        if !open {
            if name == "details" {
                self.details.pop();
            } else if name == "summary"
                && let Some(state @ Details::Summary) = self.details.last_mut()
            {
                *state = Details::Closed;
            }
            return self.suppressed();
        }
        let hidden = matches!(
            name,
            "template"
                | "object"
                | "embed"
                | "input"
                | "select"
                | "button"
                | "canvas"
                | "svg"
                | "audio"
                | "video"
                | "datalist"
        ) || tag.attrs.iter().any(|a| match a.name.local.as_ref() {
            "hidden" => true,
            "style" => inline_hidden(&a.value),
            _ => false,
        });
        // Only the first direct summary is displayed when details is closed.
        // WebKit retains the interactive disclosure widget and its children.
        if name == "summary"
            && let Some(state @ Details::Waiting) = self.details.last_mut()
        {
            *state = if hidden {
                Details::Closed
            } else {
                Details::Summary
            };
        }
        if hidden || self.suppressed() {
            if !empty {
                self.skipped = Some((name.to_owned(), 1));
            }
            return true;
        }
        if reader && name == "details" {
            self.details.push(
                if tag.attrs.iter().any(|a| a.name.local.as_ref() == "open") {
                    Details::Open
                } else {
                    Details::Waiting
                },
            );
        }
        false
    }
}
