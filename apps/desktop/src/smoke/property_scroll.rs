use super::{Cmd, Desk, TREE_POINTS};
use gpui::{Context, PlatformInput, ScrollDelta, ScrollEvent, Window, point, px};
use std::{fs, path::Path};

pub(super) fn advance(
    step: &mut usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let path = "Свойства.md";
    let fields = (1..=40)
        .map(|i| format!("поле{i}: значение {i}\n"))
        .collect::<String>();
    let text = format!("---\n{fields}---\n{}", "Тело заметки\n".repeat(80));
    if *step == 0 {
        fs::write(root.join(path), &text).unwrap();
        s.v = s.v.rescan(&[]).unwrap().unwrap().into();
        s.edit_note(path.into(), w, cx);
    } else {
        let tab = &s.tabs[s.active];
        assert_eq!(tab.n.path, path);
        let state = tab.e.read(cx);
        let media = &tab.live.1;
        let scroll = &media.property_scroll;
        match *step {
            1 => {
                if !state.display_map().is_folded_at(0)
                    || media.property_rows.get() == 0
                    || scroll.bounds().size.height <= px(0.)
                {
                    return false;
                }
                assert_eq!(state.scroll_y_f64(), 0.);
                assert_eq!(media.property_rows.get(), 10);
            }
            2 | 3 => {
                assert_eq!(media.property_rows.get(), 10);
                let bounds = scroll.bounds();
                assert!(
                    scroll.max_offset().y > bounds.size.height,
                    "{bounds:?} {:?}",
                    scroll.max_offset()
                );
                assert!(bounds.bottom() <= state.row_bounds(42).unwrap().top() + px(1.));
                let dy = if *step == 2 {
                    assert_eq!(scroll.offset().y, px(0.));
                    TREE_POINTS.with_borrow_mut(|p| p.remove(&80107));
                    -4000.
                } else {
                    assert_eq!(scroll.offset().y, -scroll.max_offset().y);
                    let yaml = TREE_POINTS.with_borrow(|p| p[&80107]);
                    assert!(bounds.contains(&yaml), "{bounds:?} {yaml:?}");
                    4000.
                };
                w.on_next_frame(move |w, cx| {
                    w.dispatch_event(
                        PlatformInput::Scroll(ScrollEvent {
                            position: bounds.center(),
                            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                            ..Default::default()
                        }),
                        cx,
                    );
                });
            }
            4 => {
                assert_eq!(scroll.offset().y, px(0.));
                assert!(
                    scroll
                        .bounds()
                        .contains(&TREE_POINTS.with_borrow(|p| p[&80108]))
                );
                assert_eq!(state.selected_range().start, text.find("Тело").unwrap());
                assert_eq!(fs::read(root.join(path)).unwrap(), text.as_bytes());
                s.action(Cmd::Close, w, cx);
                eprintln!("Property scroll 40 fields, YAML and back, body caret and bytes OK");
                return true;
            }
            _ => unreachable!(),
        }
    }
    *step += 1;
    cx.notify();
    false
}
