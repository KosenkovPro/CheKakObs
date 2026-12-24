use super::{Cmd, Desk, Window};
use crate::conflict::Action;
use gpui::{Context, EntityInputHandler};
use std::{fs, path::Path};

const HOST: &str = "Обе.md";
const BODY: &str = "Вложения\n\n![[Первая]]\n\n![[Вторая]]\n";
const FILES: [(&str, &str, &str); 2] = [
    ("Первая.md", "Правка А", "Снаружи А"),
    ("Вторая.md", "Правка Б", "Снаружи Б"),
];
fn raw(label: &str) -> String {
    format!("\u{feff}- [ ] {label}\r\n")
}
pub(super) fn setup(dir: &Path, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    s.apply_layout(Default::default(), w, cx);
    fs::write(dir.join(HOST), BODY).unwrap();
    for (name, _, _) in FILES {
        fs::write(dir.join(name), raw("Основа")).unwrap();
    }
    s.v = vault::Vault::open(dir).unwrap().into();
    s.left = false;
    s.right = false;
    for name in [FILES[0].0, FILES[1].0, HOST] {
        s.edit_note(name.into(), w, cx);
    }
    s.split_group(false, w, cx);
    s.action(Cmd::OtherRead, w, cx);
    s.split_group(true, w, cx);
    s.action(Cmd::Read, w, cx);
    assert!(s.preview());
    s.open(FILES[1].0.into(), w, cx);
    assert!(!s.preview());
}
fn has(lines: &[vault::ReadingLine], label: &str) -> bool {
    lines.iter().any(|l| l.depth > 0 && l.text.contains(label))
}
fn check_readers(s: &Desk, a: &str, b: &str) {
    assert_eq!(s.tabs[s.active].n.path, HOST);
    for lines in [&s.page, &s.split.as_ref().unwrap().page] {
        assert!(has(lines, a) && has(lines, b));
        assert_eq!(lines.iter().filter(|l| l.task.is_some()).count(), 2);
    }
}
pub(super) fn ready(step: usize, s: &Desk) -> bool {
    let live = &s.grid.branches[0].1.live;
    let page = &s.split.as_ref().unwrap().page;
    let both = |label| live.card_text_contains(label) && has(page, label);
    match step {
        98 => both("Основа"),
        99 | 101 => {
            both("Правка А")
                && both("Правка Б")
                && !live.card_text_contains("日本")
                && !has(page, "日本")
        }
        100 => both("日本"),
        102 | 103 | 105 => s.review.as_ref().is_some_and(|r| r.data.is_some()),
        104 => both("Новее А") && both("Правка Б"),
        106 => both("Новее А") && both("Снаружи Б"),
        _ => true,
    }
}
fn review(s: &mut Desk, index: usize, w: &mut Window, cx: &mut Context<Desk>) {
    let t = s.tabs.iter().find(|t| t.n.path == FILES[index].0).unwrap();
    assert!(t.conflict.is_some() && t.draft.is_some());
    let id = t.e.entity_id();
    s.action(Cmd::Review(Action::Show(id)), w, cx);
}
pub(super) fn advance(
    step: usize,
    dir: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    match step {
        98 => {
            for (name, local, external) in FILES {
                let t = s.tabs.iter().find(|t| t.n.path == name).unwrap();
                t.e.update(cx, |ed, cx| {
                    ed.set_selected_range(0..ed.text().len(), cx);
                    ed.replace(format!("- [ ] {local}\n"), w, cx);
                });
                fs::write(dir.join(name), raw(external)).unwrap();
            }
            assert!(!s.sync(w, cx));
            assert_eq!(
                s.tabs
                    .iter()
                    .filter(|t| t.conflict.is_some() && t.draft.is_some())
                    .count(),
                2
            );
        }
        99 => {
            let e = s.tabs[s.active].e.clone();
            e.update(cx, |ed, cx| {
                let at = ed.text().len() - 1;
                ed.set_selected_range(at..at, cx);
                ed.replace_and_mark_text_in_range(None, "にほん", Some(3..3), w, cx);
            });
            assert!(e.read(cx).is_composing());
            assert!(e.read(cx).value().contains("にほん"));
            s.reload_page(cx);
            let page = &s.split.as_ref().unwrap().page;
            assert!(has(page, "Правка Б") && !has(page, "にほん"));
            e.update(cx, |ed, cx| ed.replace_text_in_range(None, "日本", w, cx));
        }
        100 => {
            assert!(s.tabs[s.active].e.read(cx).value().contains("日本"));
            w.on_next_frame(|w, cx| {
                super::scripted_key("ctrl-z", w, cx);
            });
        }
        101 => {
            assert_eq!(
                s.tabs[s.active].e.read(cx).value().as_ref(),
                "- [ ] Правка Б\n"
            );
            assert!(!s.sync(w, cx));
            s.open(HOST.into(), w, cx);
            check_readers(s, "Правка А", "Правка Б");
            review(s, 0, w, cx);
        }
        102 => {
            fs::write(dir.join(FILES[0].0), raw("Новее А")).unwrap();
            s.action(Cmd::KeepBoth, w, cx);
            assert_eq!(s.tabs.iter().filter(|t| t.conflict.is_some()).count(), 2);
            check_readers(s, "Правка А", "Правка Б");
        }
        103 => {
            assert!(s.review.as_ref().unwrap().notice.contains("изменилась"));
            s.action(Cmd::KeepBoth, w, cx);
        }
        104 => {
            assert!(s.review.is_none());
            check_readers(s, "Новее А", "Правка Б");
            assert_eq!(s.tabs.iter().filter(|t| t.conflict.is_some()).count(), 1);
            assert!(!s.grid.branches[0].1.live.card_text_contains("Правка А"));
            review(s, 1, w, cx);
        }
        105 => {
            s.action(Cmd::KeepBoth, w, cx);
        }
        106 => {
            assert!(s.review.is_none());
            check_readers(s, "Новее А", "Снаружи Б");
            assert!(!s.grid.branches[0].1.live.card_text_contains("Правка Б"));
            for (i, (name, local, external)) in FILES.into_iter().enumerate() {
                assert_eq!(
                    fs::read_to_string(dir.join(name)).unwrap(),
                    raw(if i == 0 { "Новее А" } else { external })
                );
                let copy = s
                    .tabs
                    .iter()
                    .find(|t| t.n.text == format!("- [ ] {local}\n"))
                    .unwrap();
                assert_ne!(copy.n.path, name);
                assert!(copy.conflict.is_none() && copy.draft.is_none());
                assert_eq!(
                    fs::read_to_string(dir.join(&copy.n.path)).unwrap(),
                    raw(local)
                );
            }
            assert_eq!(fs::read(dir.join(HOST)).unwrap(), BODY.as_bytes());
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            eprintln!(
                "Grid linked conflicts IME preedit, commit, undo, stale review, two copies and both readers OK"
            );
            return true;
        }
        _ => unreachable!(),
    }
    false
}
