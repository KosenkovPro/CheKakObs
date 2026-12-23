use super::{Cmd, Desk, Window, click_modifiers, live_click};
use crate::settings::Setting;
use gpui::{Context, Modifiers, MouseButton};
use std::{fs, path::Path};

const NOTE: &str = "Поход.md";
const TEXT: &str = "\u{feff}Маршрут\r\n#Путь/Ёж и #Берег\r\n`#Код` и [#Подпись](Дом.md)\r\nКонец";
pub(super) fn step(
    i: usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let dir = root.join("live-tags");
    let file = dir.join(NOTE);
    let click = |token: &str, control: bool, shift: bool, w: &mut Window| {
        let t = &s.tabs[s.active];
        let e = t.e.read(cx);
        if s.workspace.live && !t.live.current_for_test(e) {
            return false;
        }
        let at = e.value().find(token).unwrap();
        let Some(bounds) = e.range_to_bounds(&(at..at + token.len())) else {
            return false;
        };
        let pos = bounds.center();
        w.on_next_frame(move |w, cx| {
            if shift {
                click_modifiers(
                    pos,
                    MouseButton::Left,
                    Modifiers {
                        shift: true,
                        ..Default::default()
                    },
                    w,
                    cx,
                )
            } else {
                live_click(pos, control, w, cx)
            }
        });
        true
    };
    match i {
        0 => {
            fs::create_dir(&dir).unwrap();
            fs::write(&file, TEXT).unwrap();
            fs::write(dir.join("Дом.md"), "---\ntags: [путь/ёж]\n---\nДом").unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.action(Cmd::Open(NOTE.into()), w, cx);
            if s.preview() {
                s.action(Cmd::Read, w, cx)
            }
            if !s.workspace.live {
                s.change_setting(Setting::Live, w, cx).unwrap()
            }
        }
        1 => return click("#Код", false, false, w),
        2 => {
            assert!(s.term.is_empty());
            return click("#Подпись", false, false, w);
        }
        3 => {
            assert!(s.term.is_empty());
            return click("#Путь/Ёж", false, true, w);
        }
        4 => {
            assert!(s.term.is_empty() && !s.left);
            assert!(!s.tabs[s.active].e.read(cx).selected_range().is_empty());
            return click("#Путь/Ёж", false, false, w);
        }
        5..=7 => {
            let Some(r) = &s.results else { return false };
            assert!(s.left && s.search_open && s.at_note(NOTE));
            assert_eq!(s.q.read(cx).value().as_ref(), s.term);
            if i == 6 {
                assert_eq!(s.term, "tag:#Путь/Ёж tag:#Берег");
                assert_eq!(r.files, 1);
                assert_eq!(r.groups[0].path, NOTE);
            } else {
                assert_eq!(s.term, "tag:#Путь/Ёж");
                assert_eq!(r.files, 2);
            }
            if i < 7 {
                return click("#Берег", true, false, w);
            }
            s.change_setting(Setting::VaultSearch, w, cx).unwrap();
        }
        8 => return click("#Берег", false, false, w),
        9 => {
            assert_eq!(s.status, "Поиск выключен");
            assert!(s.term.is_empty());
            assert_eq!(s.parked_query.as_deref(), Some("tag:#Путь/Ёж"));
            s.change_setting(Setting::VaultSearch, w, cx).unwrap();
            s.change_setting(Setting::Live, w, cx).unwrap();
        }
        10 => return click("#Берег", false, false, w),
        11 => {
            assert!(s.term.is_empty());
            s.change_setting(Setting::Live, w, cx).unwrap();
            s.change_setting(Setting::Tags, w, cx).unwrap();
        }
        12 => return click("#Берег", false, false, w),
        13 => {
            assert_eq!(s.term, "tag:#Берег");
            assert!(s.parked_query.is_none());
            assert!(!s.workspace.tags);
            s.change_setting(Setting::Tags, w, cx).unwrap();
            assert!(s.sync(w, cx));
            assert_eq!(fs::read_to_string(file).unwrap(), TEXT);
            eprintln!(
                "Live tags Unicode, search, Ctrl, selection, exclusions, source and modules OK"
            );
        }
        _ => unreachable!(),
    }
    true
}
