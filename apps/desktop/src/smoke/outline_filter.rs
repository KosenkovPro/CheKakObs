use super::{Cmd, Desk, OUTLINE_NOTE, PASSED, RightTab, scripted_key};
use gpui::{Context, Entity, Pixels, Size, Window, point, px, size};
use std::sync::atomic::Ordering;
const QUERY: &str = "ТеМа 1";
const NAME: &str = "Структура с фильтром";

struct Probe {
    desk: Entity<Desk>,
    stage: usize,
    first: Option<usize>,
    size: Option<Size<Pixels>>,
    waits: usize,
}

pub(super) fn start(desk: Entity<Desk>, w: &mut Window, load: bool) {
    Probe {
        desk,
        stage: if load { 3 } else { 0 },
        first: None,
        size: None,
        waits: 0,
    }
    .schedule(w);
}
impl Probe {
    fn schedule(mut self, w: &mut Window) {
        w.on_next_frame(move |w, _| {
            w.on_next_frame(move |w, cx| {
                let desk = self.desk.clone();
                let done = desk.update(cx, |s, cx| self.advance(s, w, cx));
                if done {
                    PASSED.store(true, Ordering::SeqCst);
                    w.remove_window();
                } else {
                    self.schedule(w);
                }
            })
        });
    }
    fn advance(&mut self, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) -> bool {
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        if self.stage == 5 {
            assert_eq!(s.panel_index(RightTab::Outline), Some(s.active));
            assert!(
                s.outline_panel
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .value()
                    .is_empty()
            );
            s.show_manager(w, cx);
            s.manage(Cmd::LoadLayout(NAME.into()), w, cx);
            self.stage += 1;
            return false;
        }
        let index = s.panel_index(RightTab::Outline).unwrap();
        let tree = &s.tabs[index].outline;
        let input = s.outline_panel.as_ref().unwrap().clone();
        let query = input.read(cx).value().to_string();
        let y = |scroll: &gpui::ScrollHandle| f32::from(-scroll.offset().y).round() as u32;
        assert_eq!(s.tabs[s.active].n.path, "A.md");
        assert_eq!(
            s.panel_path(RightTab::Outline).as_deref(),
            Some(OUTLINE_NOTE)
        );
        assert_eq!(y(&tree.scroll), 870);
        match self.stage {
            0 => {
                assert_eq!(query, "");
                input.update(cx, |q, cx| q.set_value(QUERY, w, cx));
            }
            1 => {
                assert_eq!(query, QUERY);
                assert_eq!(y(&tree.results), 0);
                assert!(tree.results.max_offset().y > px(510.));
                tree.results.set_offset(point(px(0.), px(-510.)));
            }
            2 => {
                assert_eq!(y(&tree.results), 510);
                s.show_manager(w, cx);
                s.manager
                    .as_ref()
                    .unwrap()
                    .name
                    .update(cx, |q, cx| q.set_value(NAME, w, cx));
                s.manage(Cmd::SaveLayout, w, cx);
                s.manage(Cmd::DismissLayouts, w, cx);
                assert!(s.save_session(w, cx));
                let data = s.v.layouts().unwrap();
                for layout in [&data.named[NAME], data.last.as_ref().unwrap()] {
                    let state = layout.tabs[index].outline.as_ref().unwrap();
                    assert_eq!(state.scroll_y, 870);
                    assert_eq!(state.folded, [0, 3]);
                    let filter = state.filter.as_ref().unwrap();
                    assert_eq!((filter.query.as_str(), filter.scroll_y), (QUERY, 510));
                }
                return true;
            }
            3 => {
                assert_eq!(query, QUERY);
                assert_eq!(y(&tree.results), 510);
                self.first = tree.first_result.get();
                assert!(self.first.is_some_and(|i| i > 0));
                input.update(cx, |q, cx| q.set_value("Второй", w, cx));
            }
            4 => {
                assert_eq!(query, "Второй");
                assert_eq!(y(&tree.results), 0);
                assert_eq!(tree.first_result.get(), Some(0));
                s.action(Cmd::PinPanel(RightTab::Outline), w, cx);
            }
            6 => {
                assert_eq!(query, QUERY);
                assert_eq!(y(&tree.results), 510);
                assert_eq!(tree.first_result.get(), self.first);
                let before = w.viewport_size();
                self.size = Some(before);
                w.resize(size(
                    (before.width - px(90.)).max(px(640.)),
                    (before.height - px(110.)).max(px(420.)),
                ));
            }
            7 => {
                if Some(w.viewport_size()) == self.size {
                    self.waits += 1;
                    assert!(self.waits < 50, "window did not resize");
                    return false;
                }
                assert_eq!(tree.first_result.get(), self.first);
                assert_eq!(y(&tree.results), 510);
                input.update(cx, |q, cx| q.focus(w, cx));
                w.on_next_frame(|w, cx| scripted_key("escape", w, cx));
            }
            8 => {
                assert_eq!(query, "");
                assert_eq!(tree.list_scroll().offset().y, px(-870.));
                assert!(tree.scroll.bounds().size.height > px(0.));
                s.show_manager(w, cx);
                s.manage(Cmd::LoadLayout(NAME.into()), w, cx);
                assert!(s.save_session(w, cx));
                return true;
            }
            _ => unreachable!(),
        }
        self.stage += 1;
        cx.notify();
        false
    }
}
