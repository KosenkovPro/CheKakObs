use super::{Cmd, Desk, TREE_POINTS, Window};
use gpui::{AnyWindowHandle, Context};
use std::{fs, path::Path};
const A: &str = "Альфа.md";
const B: &str = "Бета.md";
const C: &str = "Отдельно.md";
const ROOT: &str = "Конфликты окон";
fn raw(text: &str) -> String {
    format!("\u{feff}{text}\r\n")
}
fn tab<'a>(s: &'a Desk, name: &str) -> &'a crate::Tab {
    s.tabs.iter().find(|t| t.n.path == name).unwrap()
}
pub(super) fn setup(dir: &Path, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    s.apply_layout(Default::default(), w, cx);
    let root = dir.join(ROOT);
    fs::create_dir(&root).unwrap();
    for path in [A, B, C] {
        fs::write(root.join(path), raw("Основа")).unwrap();
    }
    s.v = vault::Vault::open(&root).unwrap().into();
    s.layouts = s.v.layouts().unwrap();
    s.recent_documents.clear();
    for path in [A, B, C] {
        s.edit_note(path.into(), w, cx);
    }
    let [a, b, c] = [A, B, C].map(|n| tab(s, n).e.entity_id());
    TREE_POINTS.with_borrow_mut(|p| p.remove(&188530));
    s.detach_group(vec![a, b], None, Default::default(), w, cx);
    s.detach_editor(c, None, w, cx);
}
pub(super) fn ready(step: usize, s: &Desk) -> bool {
    match step {
        159 => s.popouts.len() == 2,
        160 => s.tabs.iter().filter(|t| t.conflict.is_some()).count() == 2,
        161 => s.popouts.len() == 1,
        162 | 167 => TREE_POINTS.with_borrow(|p| p.contains_key(&188530)),
        163..=165 | 168 => s.review.as_ref().is_some_and(|r| r.data.is_some()),
        170 => s.popouts.is_empty(),
        _ => true,
    }
}
fn edit(s: &Desk, name: &str, text: &str, cx: &mut Context<Desk>) {
    let t = tab(s, name);
    t.popout
        .unwrap()
        .update(cx, |_, w, cx| {
            t.e.update(cx, |ed, cx| {
                ed.set_selected_range(0..ed.text().len(), cx);
                ed.replace(format!("{text}\n"), w, cx);
            })
        })
        .unwrap();
}
fn key(h: AnyWindowHandle, k: &'static str, cx: &mut Context<Desk>) {
    h.update(cx, |_, w, _| {
        w.on_next_frame(move |w, cx| super::scripted_key(k, w, cx))
    })
    .unwrap();
}
pub(super) fn advance(
    step: usize,
    dir: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let root = dir.join(ROOT);
    eprintln!("Window conflict step {step}");
    if step == 170 {
        for (path, disk, local) in [(A, "Диск А", "Текст А"), (B, "Диск Б2", "Текст Б2")]
        {
            assert_eq!(fs::read(root.join(path)).unwrap(), raw(disk).as_bytes());
            let copy = s
                .tabs
                .iter()
                .find(|t| t.n.text == format!("{local}\n"))
                .unwrap();
            assert!(copy.conflict.is_none() && copy.draft.is_none() && copy.popout.is_none());
            assert_ne!(copy.n.path, path);
            assert_eq!(
                fs::read(root.join(&copy.n.path)).unwrap(),
                raw(local).as_bytes()
            );
        }
        assert_eq!(fs::read(root.join(C)).unwrap(), raw("Основа").as_bytes());
        eprintln!(
            "Window conflicts two drafts, independent close, stale disk and editor, both copies OK"
        );
        return true;
    }
    let h = if step < 169 {
        tab(s, A).popout.unwrap()
    } else {
        s.popouts[0]
    };
    match step {
        159 => {
            for (name, local, external) in [(A, "Текст А", "Диск А"), (B, "Текст Б", "Диск Б")]
            {
                edit(s, name, local, cx);
                fs::write(root.join(name), raw(external)).unwrap();
            }
            key(h, "ctrl-shift-w", cx);
        }
        160 => {
            assert_eq!(s.popouts.len(), 2);
            for name in [A, B] {
                let t = tab(s, name);
                assert!(t.draft.is_some() && t.conflict.is_some());
                assert_eq!(t.popout.unwrap().window_id(), h.window_id());
            }
            key(tab(s, C).popout.unwrap(), "ctrl-shift-w", cx);
        }
        161 => {
            assert!(tab(s, C).popout.is_none());
            assert_eq!(s.window_tab(h).unwrap().n.path, A);
            key(h, "ctrl-tab", cx);
        }
        162 | 167 => {
            let name = if step == 162 { B } else { A };
            assert_eq!(s.window_tab(h).unwrap().n.path, name);
            let at = TREE_POINTS.with_borrow_mut(|p| p.remove(&188530).unwrap());
            h.update(cx, |_, other, _| {
                assert_eq!(
                    crate::placement::monitor(other),
                    crate::placement::monitor(w)
                );
                other.on_next_frame(move |w, cx| super::live_click(at, false, w, cx));
            })
            .unwrap();
        }
        163 | 164 => {
            assert_eq!(s.review.as_ref().unwrap().id, tab(s, B).e.entity_id());
            if step == 163 {
                fs::write(root.join(B), raw("Диск Б2")).unwrap();
            } else {
                assert!(s.review.as_ref().unwrap().notice.contains("изменилась"));
                edit(s, B, "Текст Б2", cx);
            }
            s.action(Cmd::KeepBoth, w, cx);
            if step == 164 {
                assert!(s.review.as_ref().unwrap().notice.contains("изменилась"));
            }
            assert_eq!(
                fs::read_dir(&root)
                    .unwrap()
                    .filter(|e| e
                        .as_ref()
                        .unwrap()
                        .path()
                        .extension()
                        .is_some_and(|ext| ext == "md"))
                    .count(),
                3
            );
        }
        165 | 168 => {
            let name = if step == 165 { B } else { A };
            assert_eq!(s.review.as_ref().unwrap().id, tab(s, name).e.entity_id());
            s.action(Cmd::KeepBoth, w, cx);
        }
        166 => {
            assert!(s.review.is_none());
            assert!(tab(s, A).conflict.is_some());
            assert_eq!(s.window_tab(h).unwrap().n.text, "Текст Б2\n");
            key(h, "ctrl-w", cx);
        }
        169 => {
            assert!(s.review.is_none());
            assert_eq!(s.window_tabs(h).len(), 1);
            key(h, "ctrl-shift-w", cx);
        }
        _ => unreachable!(),
    }
    false
}
