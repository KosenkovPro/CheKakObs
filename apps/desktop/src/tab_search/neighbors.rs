use super::*;
use gpui_component::menu::PopupMenu;
use serde_json::{Value, json};
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(crate) enum Side {
    Others,
    Left,
    Right,
}

impl Side {
    pub(crate) fn request(args: &Value) -> Result<(Self, bool), &'static str> {
        let side = match args["side"].as_str() {
            Some("others") => Self::Others,
            Some("left") => Self::Left,
            Some("right") => Self::Right,
            _ => return Err("Specify others, left or right"),
        };
        Ok((side, args["preview"].as_bool().ok_or("Specify preview")?))
    }
    pub(crate) fn includes(self, pos: usize, pivot: usize) -> bool {
        match self {
            Self::Others => pos != pivot,
            Self::Left => pos < pivot,
            Self::Right => pos > pivot,
        }
    }
    pub(crate) fn labels(d: &Desk) -> [(Self, &'static str); 3] {
        let lang = d.appearance.language;
        [
            (
                Self::Others,
                lang.text("Закрыть другие вкладки", "Close other tabs"),
            ),
            (
                Self::Left,
                lang.text("Закрыть вкладки слева", "Close tabs to the left"),
            ),
            (
                Self::Right,
                lang.text("Закрыть вкладки справа", "Close tabs to the right"),
            ),
        ]
    }
}

// A nested pane can become the secondary pane on the first close. Follow its
// actual strip, checking the remaining visual order before every further close.
struct Row {
    group: std::sync::Weak<()>,
    items: Vec<Hit>,
    pivot: usize,
    protected: Vec<bool>,
}
impl Row {
    fn capture(d: &Desk, anchor: &Hit) -> Option<Self> {
        anchor.main_group(d)?;
        let group = anchor.group.clone()?;
        let items = Self::items(d, &group);
        let pivot = items.iter().position(|h| h.same(anchor))?;
        let protected = Self::protected(d, &items);
        Some(Self {
            group,
            items,
            pivot,
            protected,
        })
    }
    fn items(d: &Desk, group: &std::sync::Weak<()>) -> Vec<Hit> {
        d.open_tab_hits()
            .into_iter()
            .filter(|h| {
                matches!(h.place, Place::Main(_))
                    && h.group.as_ref().is_some_and(|g| g.ptr_eq(group))
            })
            .collect()
    }
    fn protected(d: &Desk, items: &[Hit]) -> Vec<bool> {
        let detached: std::collections::HashSet<_> = d
            .tabs
            .iter()
            .filter(|t| t.popout.is_some())
            .map(|t| t.e.entity_id())
            .collect();
        items
            .iter()
            .map(|h| {
                h.pinned == Some(true)
                    || match &h.pick {
                        Pick::Note(_) => h.editor.is_none_or(|id| detached.contains(&id)),
                        Pick::File(path) => d.files_out.contains_key(path),
                        Pick::Blank(_) => false,
                        _ => true,
                    }
            })
            .collect()
    }
    fn matches_row(d: &Desk, row: &[Hit], expected: &[Hit], protected: &[bool]) -> bool {
        row.len() == expected.len()
            && Self::protected(d, row) == protected
            && row.iter().zip(expected).all(|(now, old)| {
                now.pick == old.pick
                    && now.slot == old.slot
                    && now.editor == old.editor
                    && now.linked_path == old.linked_path
                    && now.conflict == old.conflict
                    && now.pinned == old.pinned
            })
    }
    fn targets(&self, side: Side) -> impl DoubleEndedIterator<Item = usize> + '_ {
        (0..self.items.len()).filter(move |&i| side.includes(i, self.pivot) && !self.protected[i])
    }
    fn run(
        &self,
        d: &mut Desk,
        side: Side,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<usize, (usize, &'static str)> {
        Views::guard_tabs(d, cx).map_err(|e| (0, e))?;
        for i in self.targets(side) {
            let h = &self.items[i];
            if h.conflict
                || match &h.pick {
                    Pick::Note(path) => d
                        .tabs
                        .iter()
                        .any(|t| t.n.path == *path && (t.opening || t.conflict.is_some())),
                    Pick::File(path) => d.file_openings.contains_key(path),
                    _ => false,
                }
            {
                return Err((0, "Finish loading or resolve conflicts before closing tabs"));
            }
        }
        let mut expected = self.items.clone();
        let mut protected = self.protected.clone();
        let mut closed = 0;
        let mut row = Self::items(d, &self.group);
        if !Self::matches_row(d, &row, &expected, &protected) {
            return Err((0, "Tab strip changed"));
        }
        for i in self.targets(side).rev() {
            let role = row[i].main_group(d).ok_or((closed, "Group changed"))?;
            d.close_main_view(role, row[i].pick.clone(), w, cx)
                .map_err(|e| (closed, e))?;
            protected.remove(i);
            if let Pick::Blank(removed) = expected.remove(i).pick {
                for h in &mut expected {
                    if let Pick::Blank(index) = &mut h.pick
                        && *index > removed
                    {
                        *index -= 1;
                    }
                }
            }
            row = Self::items(d, &self.group);
            if !Self::matches_row(d, &row, &expected, &protected) {
                return Err((closed, "Could not verify tab closure"));
            }
            closed += 1;
        }
        Ok(closed)
    }
}

impl Desk {
    pub(super) fn neighbor_items(
        mut menu: PopupMenu,
        desk: &Entity<Desk>,
        hit: &Hit,
        cx: &App,
    ) -> PopupMenu {
        let d = desk.read(cx);
        let Some(row) = Row::capture(d, hit).map(Rc::new) else {
            return menu;
        };
        for (side, label) in Side::labels(d) {
            let count = row.targets(side).count();
            if count == 0 {
                continue;
            }
            let row = row.clone();
            let desk = desk.clone();
            menu = menu.item(PopupMenuItem::new(format!("{label} · {count}")).on_click(
                move |_, w, cx| {
                    desk.update(cx, |d, cx| {
                        if let Err((closed, reason)) = row.run(d, side, w, cx) {
                            d.status = format!(
                                "{} {closed}/{count} · {reason}",
                                d.appearance.language.text("Закрыто", "Closed")
                            );
                            cx.notify();
                        }
                    });
                },
            ));
        }
        menu
    }
    pub(crate) fn close_neighbors_mcp(
        &mut self,
        hit: Hit,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let (side, preview) = Side::request(args)?;
        let row = Row::capture(self, &hit).ok_or("Choose a document or start tab")?;
        let count = row.targets(side).count();
        let (closed, stopped) = if preview {
            (0, None)
        } else {
            match row.run(self, side, w, cx) {
                Ok(n) => (n, None),
                Err((0, e)) => return Err(e),
                Err((n, e)) => (n, Some(e)),
            }
        };
        Ok(json!({"preview":preview,"count":count,"closed":closed,"stopped":stopped}))
    }
}
