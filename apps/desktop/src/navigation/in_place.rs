// Restore a saved position in an existing background editor. This path
// never activates a group, opens a file or transfers a writer.
use super::*;
use gpui_component::menu::PopupMenuItem;

pub(crate) struct Local {
    origin: vault::Visit,
    editor: Entity<EditorState>,
    writer: EntityId,
}

impl Local {
    pub(super) fn capture(d: &Desk, pane: PaneTarget, cx: &App) -> Option<Self> {
        if pane == PaneTarget::Active {
            return None;
        }
        let (writer, editor) = if let Some(link) = d.pane_link(pane) {
            (link.source, d.linked_input(link, cx).ok()?.1)
        } else {
            let (tab, p) = d.split_note(pane, cx).ok()?;
            if p.state.reading {
                return None;
            }
            (tab.e.entity_id(), p.mirror.clone())
        };
        let field = editor.read(cx);
        if field.context_menu_capabilities().is_masked() || field.selection_summary().0 > 4096 {
            return None;
        }
        let origin = d.editor_visit(pane, cx)?;
        Some(Self {
            origin,
            editor,
            writer,
        })
    }

    pub(super) fn accepts(&self, point: &trail::Point<'_>) -> bool {
        let current = trail::Point::from_visit(&self.origin);
        let (Some(here), Some(there)) = (current.view, point.view) else {
            return false;
        };
        current.linked == point.linked
            && here.path == there.path
            && !here.revision.is_empty()
            && here.revision == there.revision
            && there.reading == Some(false)
            && (1..=4096).contains(&there.selections.len())
    }
}

fn valid_ranges(text: &str, ranges: &[(usize, usize, bool)]) -> bool {
    let mut sorted = ranges.to_vec();
    sorted.sort_unstable_by_key(|r| r.0);
    sorted
        .iter()
        .all(|&(a, b, _)| a <= b && text.is_char_boundary(a) && text.is_char_boundary(b))
        && sorted.windows(2).all(|pair| pair[0].1 < pair[1].0)
}

impl VisitMenu {
    pub(super) fn in_place(
        &self,
        d: &mut Desk,
        distance: usize,
        cx: &mut Context<Desk>,
    ) -> Result<Outcome, &'static str> {
        if action_blocked(d, cx) || !self.current(d) {
            return Err("Navigation changed. Read desktop_navigation again");
        }
        let local = Local::capture(d, self.pane, cx)
            .ok_or("Wait for the background editor to synchronize")?;
        let target = self
            .entries
            .iter()
            .rev()
            .nth(distance)
            .ok_or("Check the history index")?;
        let point = trail::Point::from_visit(target);
        let view = point
            .view
            .filter(|_| local.accepts(&point))
            .ok_or("This entry needs normal travel")?;
        let tab = d.link_source(local.writer).ok_or("Source unavailable")?;
        if tab.picture_paste.pending()
            || tab.html_paste.pending()
            || d.v.changed(&tab.n.path, &tab.n.rev)
            || !valid_ranges(&local.editor.read(cx).value(), &view.selections)
        {
            return Err("Note changed or editor busy. Refresh navigation");
        }
        if let Some(link) = d.pane_link(self.pane) {
            link.queue_folds(view, cx);
        } else {
            let pane = self.pane.pane(d).ok_or("Pane unavailable")?;
            pane.live.queue_folds(view, local.editor.read(cx));
        }
        let pane = self.pane.pane_mut(d).ok_or("Pane unavailable")?;
        groups::restore_editor(&local.editor, view, cx);
        let (from, to) = if self.back {
            (&mut pane.state.back, &mut pane.state.ahead)
        } else {
            (&mut pane.state.ahead, &mut pane.state.back)
        };
        let _ = trail::transfer(from, to, distance, Some(local.origin));
        cx.notify();
        Ok(Outcome::Position(true))
    }
}

pub(super) fn menu(
    menu: PopupMenu,
    desk: WeakEntity<Desk>,
    snapshot: Rc<VisitMenu>,
    local: Local,
    lang: vault::UiLanguage,
    w: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let labels = snapshot
        .entries
        .iter()
        .rev()
        .enumerate()
        .filter_map(|(i, visit)| {
            let point = trail::Point::from_visit(visit);
            local
                .accepts(&point)
                .then(|| (i, forget::label(i, &point, lang)))
        })
        .collect::<Vec<_>>();
    if labels.is_empty() {
        return menu;
    }
    menu.separator().submenu(
        lang.text(
            "Перейти без переключения группы",
            "Go without switching groups",
        ),
        w,
        cx,
        move |mut sub, _, _| {
            sub = sub
                .min_w(px(220.))
                .max_w(px(460.))
                .max_h(px(420.))
                .scrollable(true);
            for (i, label) in &labels {
                let index = *i;
                let desk = desk.clone();
                let snapshot = snapshot.clone();
                sub = sub.item(PopupMenuItem::new(label.clone()).on_click(move |_, _, cx| {
                    let _ = desk.update(cx, |d, cx| {
                        if snapshot.in_place(d, index, cx).is_err() {
                            d.status = lang
                                .text(
                                    "Обновите историю переходов этой группы",
                                    "Refresh this group's navigation history",
                                )
                                .into();
                            cx.notify();
                        }
                    });
                }));
            }
            sub
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_round_trip_keeps_every_intermediate_stop() {
        let mut back = vec![1, 2, 3, 4];
        let mut forward = vec![7, 6];
        assert_eq!(
            trail::transfer(&mut back, &mut forward, 2, Some(5)),
            Some(2)
        );
        assert_eq!(back, [1]);
        assert_eq!(forward, [7, 6, 5, 4, 3]);
        assert_eq!(
            trail::transfer(&mut forward, &mut back, 2, Some(2)),
            Some(5)
        );
        assert_eq!(back, [1, 2, 3, 4]);
        assert_eq!(forward, [7, 6]);
        assert_eq!(trail::transfer(&mut back, &mut forward, 4, Some(5)), None);
        assert_eq!(back, [1, 2, 3, 4]);
        assert_eq!(forward, [7, 6]);
        assert_eq!(trail::transfer(&mut back, &mut forward, 0, None), Some(4));
        assert_eq!(forward, [7, 6]);
    }

    #[test]
    fn in_place_requires_distinct_utf8_ranges_in_any_primary_order() {
        let text = "ёж 😀";
        assert!(valid_ranges(text, &[(5, 9, true), (0, 4, false)]));
        assert!(!valid_ranges(text, &[(1, 4, false)]));
        assert!(!valid_ranges(text, &[(0, 4, false), (4, 9, true)]));
        assert!(!valid_ranges(text, &[(0, 9, false), (2, 2, false)]));
        assert!(!valid_ranges(text, &[(9, 0, true)]));
        assert!(!valid_ranges(text, &[(0, 10, true)]));
    }
}
