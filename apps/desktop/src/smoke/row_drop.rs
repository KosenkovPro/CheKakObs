use super::{Cmd, Desk, Window, empty_groups};
use gpui::{Context, EntityId, Focusable, point, px};

#[derive(Default)]
pub(super) struct Check {
    step: usize,
    original: Option<vault::Layout>,
    editor: Option<EntityId>,
    last: usize,
}

impl Check {
    pub fn advance(
        &mut self,
        s: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
        waiting: usize,
    ) -> bool {
        assert!(waiting < 50, "scrolled group drop step {}", self.step);
        let path = "Перенос между группами.md";
        let verify = |stage: &str, t: &crate::Tab, cx: &gpui::App| {
            assert_eq!(t.n.path, path);
            let e = t.e.read(cx);
            let text = e.value();
            eprintln!(
                "Row drop {stage}: bytes={} selection={:?}",
                text.len(),
                e.selected_range()
            );
            assert!(text.as_ref() == "Проверка");
            assert!(t.n.text == "Проверка");
            assert_eq!(e.selected_range(), 2..8);
        };
        match self.step {
            0 => {
                assert!(s.save_session(w, cx), "{:?}", s.layout_error);
                self.original = s.layouts.last.clone();
                self.last = s.group_tabs().len() - 1;
                s.action(Cmd::Split(false), w, cx);
                s.action(Cmd::SwitchGroup, w, cx);
                s.action(Cmd::NewTab, w, cx);
                s.action(Cmd::Popout, w, cx);
            }
            1 | 3 => {
                let blank = self.step == 1;
                let Some(h) = s.popouts.iter().copied().find(|&h| {
                    if blank {
                        s.window_blanks
                            .get(&h.window_id())
                            .is_some_and(|v| v == &[true])
                            && s.window_tab(h).is_none()
                    } else {
                        s.window_tab(h).is_some_and(|t| t.n.path == path)
                    }
                }) else {
                    return false;
                };
                let row = &s.strips[0].scroll;
                let split = &s.split.as_ref().unwrap().state;
                assert!(split.second_active);
                assert_eq!(split.other.len(), self.last + 1);
                assert!(row.offset().x < px(-500.), "row offset {:?}", row.offset());
                let Some(bounds) = row.bounds_for_item(self.last) else {
                    return false;
                };
                let hit = bounds.center() + row.offset() - point(px(6.), px(0.));
                if !row.bounds().contains(&hit) {
                    return false;
                }
                let child = &s.window_rows[&h.window_id()].scroll;
                let Some(tab) = child.bounds_for_item(0) else {
                    return false;
                };
                let from = tab.center() + child.offset();
                let target = w.bounds().origin + hit;
                if !blank {
                    let t = s.window_tab(h).unwrap();
                    assert_eq!(Some(t.e.entity_id()), self.editor);
                    verify("child", t, cx);
                }
                w.activate_window();
                h.update(cx, |_, other, _| {
                    empty_groups::drag(from, target - other.bounds().origin, other)
                })
                .unwrap();
            }
            2 => {
                if s.empty_index().is_none() {
                    return false;
                }
                assert_eq!(s.empty_tabs, [true]);
                assert_eq!(s.empty_slots.before(self.last), 0..1);
                assert!(!s.split.as_ref().unwrap().state.second_active);
                assert!(s.view_focus.is_focused(w));
                assert!(s.save_session(w, cx), "{:?}", s.layout_error);
                s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
                assert_eq!(s.empty_slots.before(self.last), 0..1);
                assert_eq!(s.empty_index(), Some(0));
                s.action(Cmd::SwitchGroup, w, cx);
                s.open(path.into(), w, cx);
                if s.preview() {
                    s.action(Cmd::Read, w, cx);
                }
                assert!(!s.preview());
                assert!(s.tabs[s.active].e.read(cx).value().as_ref() == "Проверка");
                s.tabs[s.active]
                    .e
                    .update(cx, |e, cx| e.set_selected_range(2..8, cx));
                verify("main", &s.tabs[s.active], cx);
                self.editor = Some(s.tabs[s.active].e.entity_id());
                s.action(Cmd::Popout, w, cx);
            }
            4 => {
                if s.tabs
                    .iter()
                    .any(|t| t.n.path == path && t.popout.is_some())
                {
                    return false;
                }
                let split = &s.split.as_ref().unwrap().state;
                assert!(!split.second_active);
                assert_eq!(split.current[self.last], path);
                assert_eq!(split.current[self.last + 1], "Длинная вкладка 15.md");
                assert!(split.other.iter().all(|v| v.path != path));
                assert_eq!(s.empty_tabs, [false]);
                assert_eq!(s.empty_slots.before(self.last + 1), 0..1);
                let editor = &s.tabs[s.active].e;
                assert_eq!(Some(editor.entity_id()), self.editor);
                assert!(!s.preview());
                verify("returned", &s.tabs[s.active], cx);
                let disk = s.v.read(path).unwrap();
                assert!(disk.text == "Проверка");
                assert_eq!(disk.rev, s.tabs[s.active].n.rev);
                assert!(editor.read(cx).focus_handle(cx).is_focused(w));
                assert!(s.save_session(w, cx), "{:?}", s.layout_error);
                s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
                assert_eq!(s.group_tabs()[self.last].n.path, path);
                assert_eq!(s.tabs[s.active].n.path, path);
                s.action(Cmd::Cycle(true), w, cx);
                assert_eq!(s.empty_index(), Some(0));
                s.action(Cmd::Cycle(true), w, cx);
                assert_eq!(s.tabs[s.active].n.path, "Длинная вкладка 15.md");
                assert_eq!(s.v.read(path).unwrap().text, "Проверка");
                s.apply_layout(self.original.take().unwrap(), w, cx);
                eprintln!(
                    "Inactive scrolled group: blank and Markdown drops, focus, order and restore OK"
                );
            }
            _ => return true,
        }
        self.step += 1;
        cx.notify();
        false
    }
}
