use super::*;
use unicode_normalization::UnicodeNormalization;

// Use the same physical shortcuts in both trees, including Cyrillic layouts.
// Ctrl remains an alias for Command on macOS, but never combine the two.
pub(crate) fn primary(m: Modifiers) -> bool {
    crate::hotkeys::primary(m) && !(m.platform && m.control)
}

pub(crate) fn selection_key(e: &KeyDownEvent) -> Option<&'static str> {
    let k = &e.keystroke;
    if !primary(k.modifiers) || k.modifiers.alt {
        return None;
    }
    if matches!(k.key.as_str(), "space" | " ") {
        return Some(if k.modifiers.shift {
            "addRange"
        } else {
            "toggle"
        });
    }
    match crate::hotkeys::chord(k).as_deref() {
        Some("Ctrl+A") => Some("selectAll"),
        Some("Ctrl+C") => Some("path"),
        Some("Ctrl+Shift+C") => Some("link"),
        _ => None,
    }
}

pub(crate) fn open_key(d: &Desk, path: &str, m: Modifiers) -> Option<&'static str> {
    use crate::search_panel::{SearchOpen, SearchPlace};
    if !primary(m) {
        return None;
    }
    match SearchOpen::from_modifiers(m) {
        SearchOpen::Duplicate if d.can_open_document_tab(path) => Some("openDuplicate"),
        SearchOpen::Place(SearchPlace::Window) if d.tree_window_available(path) => Some("window"),
        SearchOpen::Place(SearchPlace::Split { down }) if d.can_split_document(path) => {
            Some(if down { "openDown" } else { "openRight" })
        }
        _ => None,
    }
}

#[derive(Default)]
pub(crate) struct TypeAhead {
    buffer: String,
    last: Option<std::time::Instant>,
}

fn normalized(input: &str) -> impl Iterator<Item = char> + '_ {
    input.nfc().flat_map(char::to_lowercase).nfc()
}

fn prefix_index(
    rows: &[String],
    current: Option<usize>,
    query: &str,
    refine: bool,
) -> Option<usize> {
    let start = current.map_or(0, |i| i + usize::from(!refine));
    let needle = normalized(query).collect::<String>();
    (start..rows.len()).chain(0..start).find(|&i| {
        let name = rows[i]
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or_default();
        let mut chars = normalized(name);
        needle.chars().all(|c| chars.next() == Some(c))
    })
}

impl TypeAhead {
    // Capture only printable characters while the explorer has keyboard focus.
    // Key names describe physical positions on some platforms, key_char the layout.
    pub(crate) fn typed(&mut self, e: &KeyDownEvent) -> Option<String> {
        let k = &e.keystroke;
        let m = k.modifiers;
        let value = k.key_char.as_deref().unwrap_or(&k.key);
        if m.control
            || m.platform
            || m.alt
            || k.key == "space"
            || value.chars().count() != 1
            || value.contains(char::is_control)
            || value.trim().is_empty()
        {
            self.last = None;
            return None;
        }
        let now = std::time::Instant::now();
        if self
            .last
            .is_none_or(|t| now.duration_since(t).as_millis() > 900)
            || normalized(&self.buffer).eq(normalized(value))
            || self.buffer.len() >= 1024
        {
            self.buffer.clear();
        }
        self.buffer.push_str(value);
        self.last = Some(now);
        Some(self.buffer.clone())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Navigation<'a> {
    key: &'a str,
    prefix: Option<&'a str>,
    shift: bool,
    additive: bool,
}

pub(crate) struct Step {
    pub op: &'static str,
    pub target: String,
    pub anchor: Option<String>,
    pub index: usize,
}

impl<'a> Navigation<'a> {
    pub fn typed(prefix: &'a str) -> Self {
        Self {
            key: "prefix",
            prefix: Some(prefix),
            shift: false,
            additive: false,
        }
    }
    pub fn keyboard(key: &'a str, shift: bool, additive: bool) -> Option<Self> {
        (vertical_key(key) || matches!(key, "left" | "right")).then_some(Self {
            key,
            prefix: None,
            shift,
            additive,
        })
    }

    pub fn command(a: &'a serde_json::Value) -> Result<Self, &'static str> {
        let key = match a["direction"].as_str() {
            Some("nextMatch") => "nextMatch",
            Some("first") => "home",
            Some("last") => "end",
            Some("pageUp") => "pageup",
            Some("pageDown") => "pagedown",
            Some(k @ ("left" | "right" | "up" | "down")) => k,
            _ => return Err("Choose a tree direction"),
        };
        let (shift, additive) = match a.get("mode").map(|v| v.as_str()) {
            None | Some(Some("focus")) => (false, false),
            Some(Some("range")) => (true, false),
            Some(Some("moveCursor")) => (false, true),
            Some(Some("addRange")) => (true, true),
            _ => return Err("Invalid tree navigation mode"),
        };
        let prefix = match (key, a.get("prefix")) {
            ("nextMatch", Some(value)) => Some(
                value
                    .as_str()
                    .filter(|p| {
                        !p.is_empty() && p.chars().count() <= 256 && !p.contains(char::is_control)
                    })
                    .ok_or("Supply a file name prefix")?,
            ),
            ("nextMatch", None) => return Err("Supply a file name prefix"),
            (_, Some(_)) => return Err("prefix requires nextMatch"),
            _ => None,
        };
        if additive && !vertical_key(key) && prefix.is_none() {
            return Err("moveCursor and addRange require a vertical direction");
        }
        Ok(Self {
            key,
            prefix,
            shift,
            additive,
        })
    }

    pub fn resolve(
        self,
        rows: &[String],
        folds: &BTreeSet<String>,
        current: Option<&str>,
        page: usize,
        held: bool,
    ) -> Option<Step> {
        let at = current.and_then(|path| rows.iter().position(|p| p == path));
        let i = at.unwrap_or(0);
        let path = rows.get(i)?;
        let folder = path.ends_with('/');
        let folded = folds.contains(path);
        let index = match self.key {
            "nextMatch" | "prefix" => {
                let q = self.prefix?;
                prefix_index(rows, at, q, self.key == "prefix" && q.chars().count() > 1)?
            }
            key if vertical_key(key) => vertical_target(key, at, rows.len(), page),
            "left" | "right" if folder && (self.shift || folded == (self.key == "right")) => {
                if held {
                    return None;
                }
                let op = match (self.shift, self.key) {
                    (true, "left") => "collapseBranch",
                    (true, _) => "expandBranch",
                    (false, "left") => "collapse",
                    _ => "expand",
                };
                return Some(Step {
                    op,
                    target: path.clone(),
                    anchor: None,
                    index: i,
                });
            }
            "left" => {
                let slash = path.trim_end_matches('/').rfind('/')?;
                rows[..i].iter().rposition(|p| p == &path[..=slash])?
            }
            "right" if folder => {
                if rows.get(i + 1).is_some_and(|p| p.starts_with(path)) {
                    i + 1
                } else {
                    i
                }
            }
            _ => return None,
        };
        let op = match (self.additive, self.shift) {
            (true, true) => "addRange",
            (true, false) => "moveCursor",
            (false, true) => "range",
            _ => "focus",
        };
        Some(Step {
            op,
            index,
            target: rows[index].clone(),
            anchor: (self.shift || self.additive).then(|| path.clone()),
        })
    }
}

impl Desk {
    pub(crate) fn navigate_tree(
        &mut self,
        nav: Navigation<'_>,
        held: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = page_step(&self.tree_scroll, tree_style::Style::new(self).row_height);
        let current = self
            .tree_cursor
            .as_deref()
            .or_else(|| self.active_tree_path());
        let Some(step) = nav.resolve(&self.paths, &self.collapsed, current, page, held) else {
            return;
        };
        if let Some(anchor) = step.anchor {
            self.selection.set_anchor_if_missing(anchor);
        }
        self.tree_cursor = Some(step.target.clone());
        match step.op {
            "collapseBranch" | "expandBranch" => {
                self.fold_branch(&step.target, step.op == "collapseBranch", cx);
                return;
            }
            "collapse" | "expand" => {
                self.selection = Default::default();
                self.selection.set_anchor_if_missing(step.target.clone());
                self.action(Cmd::Collapse(step.target), w, cx);
                return;
            }
            "range" | "addRange" => {
                self.click_tree_file(
                    &step.target,
                    Modifiers {
                        control: step.op == "addRange",
                        shift: true,
                        ..Default::default()
                    },
                    cx,
                );
            }
            "focus" => {
                self.selection = Default::default();
                self.selection.set_anchor_if_missing(step.target);
            }
            _ => {}
        }
        self.tree_scroll
            .scroll_to_item(step.index, ScrollStrategy::Nearest);
        cx.notify();
    }
}
