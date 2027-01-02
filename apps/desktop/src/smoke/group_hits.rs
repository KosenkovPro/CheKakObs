use super::{Cmd, Desk, Window, live_click, scripted_key};
use gpui::{Context, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent};
use std::{fs, path::Path};

const NOTE: &str = "Карта.md";
const OTHER: &str = "Порт.md";
const TEXT: &str = "\u{feff}Маршрут\r\n#Путь/Ёж и #Берег\r\n- [ ] Фонарь\r\n[[Порт|причал]]\r\n";
pub(super) fn step(
    i: usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let dir = root.join("group-hits");
    let file = dir.join(NOTE);
    let click = |branch: bool, token: &str, ctrl: bool, w: &mut Window| {
        let p = if branch {
            &s.grid.branches[0].1
        } else {
            s.split.as_ref().unwrap()
        };
        assert_eq!(p.state.selected, NOTE);
        let e = p.mirror.read(cx);
        if !p.live.current_for_test(e) {
            return false;
        }
        let Some(at) = e.value().find(token) else {
            return false;
        };
        let Some(bounds) = e.range_to_bounds(&(at..at + token.len())) else {
            return false;
        };
        let pos = bounds.center();
        w.on_next_frame(move |w, cx| live_click(pos, ctrl, w, cx));
        true
    };
    match i {
        0 => {
            fs::create_dir(&dir).unwrap();
            fs::write(&file, TEXT).unwrap();
            fs::write(dir.join(OTHER), "Порт\n#Берег").unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.action(Cmd::Open(NOTE.into()), w, cx);
            if s.preview() {
                s.action(Cmd::Read, w, cx)
            }
            s.action(Cmd::Split(false), w, cx);
            s.action(Cmd::Open(OTHER.into()), w, cx);
        }
        1 => return click(false, "#Путь/Ёж", false, w),
        2 => {
            assert!(
                s.at_note(NOTE) && s.split.as_ref().unwrap().state.second_active,
                "{}",
                s.status
            );
            assert_eq!(s.term, "tag:#Путь/Ёж");
            s.action(Cmd::Split(true), w, cx);
            s.action(Cmd::Open(OTHER.into()), w, cx)
        }
        3 => return click(true, "#Берег", true, w),
        4 => {
            assert!(s.at_note(NOTE));
            assert_eq!(s.term, "tag:#Путь/Ёж tag:#Берег");
            let Some(r) = &s.results else { return false };
            assert_eq!(r.files, 1);
            s.action(Cmd::MergeGroups, w, cx);
            s.action(Cmd::Clear, w, cx);
            s.left = false;
            s.action(Cmd::Split(false), w, cx);
        }
        5 => {
            let p = s.split.as_ref().unwrap();
            let mirror = p.mirror.clone();
            let e = mirror.read(cx);
            if !p.live.current_for_test(e) {
                return false;
            }
            let at = e.value().find("#Берег").unwrap();
            let Some(bounds) = e.range_to_bounds(&(at..at + "#Берег".len())) else {
                return false;
            };
            let position = bounds.center();
            let button = MouseButton::Left;
            let modifiers = Modifiers::default();
            let down = MouseDownEvent {
                button,
                position,
                modifiers,
                click_count: 1,
                first_mouse: false,
            };
            let up = MouseUpEvent {
                button,
                position,
                modifiers,
                click_count: 1,
            };
            let id = mirror.entity_id();
            s.press_mirror(id, &down, cx);
            mirror.update(cx, |e, cx| e.set_value("Другой буфер", w, cx));
            s.release_mirror(id, &up, w, cx);
            assert!(s.term.is_empty());
            s.sync_mirror(w, cx);
        }
        6 => return click(false, "[ ]", false, w),
        7 => {
            let value = s.tabs[s.active].e.read(cx).value();
            assert!(value.contains("[x] Фонарь"), "{value} {}", s.status);
            return click(false, "[x]", false, w);
        }
        8 => {
            assert!(s.tabs[s.active].e.read(cx).value().contains("[ ] Фонарь"));
            return click(false, "причал", true, w);
        }
        9 => {
            if !s.at_note(OTHER) {
                return false;
            }
            return click(false, "Маршрут", false, w);
        }
        10 => {
            assert!(s.at_note(NOTE));
            s.action(Cmd::MergeGroups, w, cx);
            assert!(s.sync(w, cx));
            assert_eq!(fs::read_to_string(&file).unwrap(), TEXT);
            s.action(Cmd::Popout, w, cx);
        }
        11 => {
            let t = s.tabs.iter().find(|t| t.n.path == NOTE).unwrap();
            let Some(h) = t.popout else { return false };
            let e = t.e.read(cx);
            if !t.live.current_for_test(e) {
                return false;
            }
            let at = e.value().find("#Берег").unwrap();
            let Some(bounds) = e.range_to_bounds(&(at..at + "#Берег".len())) else {
                return false;
            };
            let pos = bounds.center();
            let screen = w.display(cx).unwrap().id();
            h.update(cx, |_, other, cx| {
                assert_eq!(other.display(cx).unwrap().id(), screen);
                other.on_next_frame(move |w, cx| live_click(pos, false, w, cx))
            })
            .unwrap();
        }
        12 => {
            let h = s.popouts[0];
            let Some((query, files)) = crate::popout::Popout::test_search(h, cx) else {
                return false;
            };
            assert_eq!(query, "tag:#Берег");
            assert_eq!(files, 2);
            h.update(cx, |_, other, _| {
                other.on_next_frame(|w, cx| {
                    scripted_key("escape", w, cx);
                    w.on_next_frame(|w, cx| scripted_key("ctrl-shift-w", w, cx));
                })
            })
            .unwrap();
        }
        13 => {
            if !s.popouts.is_empty() {
                return false;
            }
            assert_eq!(fs::read_to_string(&file).unwrap(), TEXT);
            eprintln!("Live group tags, branch Ctrl, stale mirror, task, link, focus and popout OK")
        }
        _ => unreachable!(),
    }
    true
}
