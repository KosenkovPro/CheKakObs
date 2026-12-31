use super::*;

#[derive(Clone, Copy)]
pub(crate) struct Navigation<'a> {
    key: &'a str,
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
    pub fn keyboard(key: &'a str, shift: bool, additive: bool) -> Option<Self> {
        (vertical_key(key) || matches!(key, "left" | "right")).then_some(Self {
            key,
            shift,
            additive,
        })
    }

    pub fn command(a: &'a serde_json::Value) -> Result<Self, &'static str> {
        let key = match a["direction"].as_str() {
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
        if additive && !vertical_key(key) {
            return Err("moveCursor and addRange require a vertical direction");
        }
        Ok(Self {
            key,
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
