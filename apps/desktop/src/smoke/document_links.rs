use super::{Cmd, Desk, TREE_POINTS, Window, live_click};
use crate::{backlinks::Op, settings::Setting};
use gpui::Context;
use std::{fs, path::Path};
const NOTE: &str = "Маяк.md";
const OTHER: &str = "Другая.md";
const FROM: &str = "Остров.md";
const TEXT: &str = "На карте\r\nБерег [[Маяк]] рядом.\r\n";
const BODY: &str = "\u{feff}# Маяк\r\nОписание";
pub(super) fn step(
    i: usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let dir = root.join("document-backlinks");
    let linked = dir.join(FROM);
    let clear = || TREE_POINTS.with_borrow_mut(|p| p.retain(|n, _| !(189600..=189601).contains(n)));
    let click = |id, w: &mut Window| {
        let Some(at) = TREE_POINTS.with_borrow_mut(|p| p.remove(&id)) else {
            return false;
        };
        w.on_next_frame(move |w, cx| live_click(at, false, w, cx));
        true
    };
    if i == 7 {
        assert!(s.at_note(NOTE));
        assert!(s.status.contains("изменилась"), "{}", s.status);
        fs::write(&linked, TEXT).unwrap();
        let id = s.tabs[s.active].e.entity_id();
        s.action(Cmd::DocumentMention(id, Op::Refresh), w, cx);
        clear();
        return true;
    }
    let i = if i > 7 { i - 1 } else { i };
    match i {
        0 => {
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(NOTE), BODY).unwrap();
            fs::write(dir.join(OTHER), "Без ссылки Маяк.").unwrap();
            fs::write(&linked, TEXT).unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.action(Cmd::Open(NOTE.into()), w, cx);
            if s.preview() {
                s.action(Cmd::Read, w, cx)
            }
            assert!(!s.workspace.document_backlinks);
            assert!(
                s.commands("")
                    .iter()
                    .any(|(_, c)| matches!(c, Cmd::DocumentBacklinks))
            );
            s.action(Cmd::DocumentBacklinks, w, cx);
            clear();
        }
        1 | 3 | 5 | 7 | 9 | 13 => {
            let t = &s.tabs[s.active];
            let Some(p) = &t.footer else { return false };
            let Some(Ok(r)) = &p.result else { return false };
            assert_eq!(t.n.path, NOTE);
            assert_eq!(r.linked.len(), 1);
            assert_eq!(r.linked[0].path, FROM);
            assert_eq!(r.plain.len(), 1);
            let id = t.e.entity_id();
            match i {
                1 => {
                    assert!(!s.right && s.backlinks.is_none());
                    assert!(t.live.1.footer.borrow().is_some());
                    if !TREE_POINTS
                        .with_borrow(|p| p.contains_key(&189600) && p.contains_key(&189601))
                    {
                        return false;
                    }
                    s.action(Cmd::Backlinks, w, cx);
                    s.action(Cmd::DocumentMention(id, Op::Filter), w, cx);
                    s.tabs[s.active]
                        .footer
                        .as_ref()
                        .unwrap()
                        .filter
                        .update(cx, |v, cx| v.set_value("file:Другая", w, cx));
                }
                3 => {
                    assert!(s.preview() && !s.right);
                    return click(189600, w);
                }
                5 => {
                    if s.preview() {
                        s.action(Cmd::Read, w, cx)
                    }
                    clear();
                }
                7 => {
                    if r.linked[0].hits[0].row != 1 {
                        return false;
                    }
                    return click(189600, w);
                }
                9 => {
                    s.action(Cmd::DocumentBacklinks, w, cx);
                }
                _ => {
                    assert!(s.v.workspace().unwrap().document_backlinks);
                    s.change_setting(Setting::DocumentBacklinks, w, cx).unwrap()
                }
            }
        }
        2 => {
            let t = &s.tabs[s.active];
            let Some(Ok(r)) = &t.footer.as_ref().unwrap().result else {
                return false;
            };
            if !r.linked.is_empty() {
                return false;
            }
            assert_eq!(r.plain.len(), 1);
            let Some(Ok(side)) = &s.backlinks.as_ref().unwrap().result else {
                return false;
            };
            assert_eq!(side.linked.len(), 1);
            let id = t.e.entity_id();
            s.action(Cmd::DocumentMention(id, Op::Filter), w, cx);
            s.action(Cmd::Backlinks, w, cx);
            s.right = false;
            s.action(Cmd::Read, w, cx);
            clear()
        }
        4 => {
            if !s.at_note(FROM) {
                return false;
            }
            assert!(s.tabs[s.active].footer.is_none());
            assert!(s.preview());
            s.action(Cmd::Read, w, cx);
            s.action(Cmd::Open(NOTE.into()), w, cx)
        }
        6 => {
            assert!(!s.preview());
            let Some(at) = TREE_POINTS.with_borrow_mut(|p| p.remove(&189600)) else {
                return false;
            };
            let copy = linked.clone();
            w.on_next_frame(move |w, cx| {
                fs::write(copy, format!("Вставка\r\n{TEXT}")).unwrap();
                live_click(at, false, w, cx);
            });
            eprintln!("Document backlinks stale click dispatched");
        }
        8 => {
            if !s.at_note(FROM) {
                return false;
            }
            let e = s.tabs[s.active].e.read(cx);
            assert_eq!(&e.value()[e.selected_range()], "[[Маяк]]");
            s.action(Cmd::Open(NOTE.into()), w, cx)
        }
        10 => {
            let t = &s.tabs[s.active];
            assert!(t.footer.is_none() && t.live.1.footer.borrow().is_none());
            s.change_setting(Setting::DocumentBacklinks, w, cx).unwrap();
            s.action(Cmd::Open(OTHER.into()), w, cx)
        }
        11 => {
            assert!(s.tabs[s.active].footer.is_some());
            s.change_setting(Setting::BackLinks, w, cx).unwrap();
        }
        12 => {
            assert!(s.tabs.iter().all(|t| t.footer.is_none()));
            assert!(!s.module_available(&Cmd::DocumentBacklinks));
            s.change_setting(Setting::BackLinks, w, cx).unwrap();
            s.action(Cmd::Open(NOTE.into()), w, cx)
        }
        14 => {
            assert!(s.tabs.iter().all(|t| t.footer.is_none()));
            assert!(!s.v.workspace().unwrap().document_backlinks);
            assert_eq!(fs::read_to_string(dir.join(NOTE)).unwrap(), BODY);
            assert_eq!(fs::read_to_string(linked).unwrap(), TEXT);
            eprintln!("Document backlinks reader, editor, filter, stale click and settings OK")
        }
        15 => {
            assert!(s.at_note(NOTE));
            assert!(
                s.commands("")
                    .iter()
                    .any(|(_, c)| matches!(c, Cmd::LinkedBacklinks))
            );
            s.action(Cmd::LinkedBacklinks, w, cx);
            s.action(Cmd::LinkedBacklinks, w, cx);
            assert_eq!(s.linked_backlinks.len(), 1);
            s.action(Cmd::Open(OTHER.into()), w, cx);
        }
        16 => {
            assert!(s.at_note(OTHER));
            let l = &s.linked_backlinks[0];
            let Some(Ok(r)) = &l.panel.result else {
                return false;
            };
            assert_eq!(r.linked[0].path, FROM);
            assert_eq!(r.plain[0].path, OTHER);
            let first = l.note;
            s.action(Cmd::LinkedBacklinks, w, cx);
            assert_eq!(s.linked_backlinks.len(), 2);
            s.action(Cmd::SelectLinked(first), w, cx);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert_eq!(saved.linked_backlinks, [OTHER, NOTE]);
            s.apply_layout(saved, w, cx);
            TREE_POINTS.with_borrow_mut(|p| p.remove(&189602));
        }
        17 => {
            assert!(s.at_note(OTHER));
            assert!(!s.right);
            let l = &s.linked_backlinks[1];
            assert_eq!(
                l.note,
                s.tabs
                    .iter()
                    .find(|t| t.n.path == NOTE)
                    .unwrap()
                    .e
                    .entity_id()
            );
            let Some(Ok(r)) = &l.panel.result else {
                return false;
            };
            assert_eq!(r.linked[0].path, FROM);
            return click(189602, w);
        }
        18 => {
            if !s.at_note(FROM) {
                return false;
            }
            assert_eq!(s.linked_backlinks.len(), 2);
            let other = s.linked_backlinks[0].note;
            s.action(Cmd::CloseLinked(other), w, cx);
            assert!(s.tabs.iter().any(|t| t.n.path == OTHER));
            let plan = s.v.plan_rename(NOTE, "Фонарь.md").unwrap();
            std::sync::Arc::make_mut(&mut s.v)
                .apply_rename(plan, vault::LinkPolicy::Once)
                .unwrap();
            s.moved(NOTE, "Фонарь.md", w, cx);
        }
        19 => {
            assert_eq!(s.linked_backlinks.len(), 1);
            let Some(Ok(r)) = &s.linked_backlinks[0].panel.result else {
                return false;
            };
            assert_eq!(r.linked[0].path, FROM);
            assert!(s.save_session(w, cx));
            assert_eq!(
                s.v.layouts().unwrap().last.unwrap().linked_backlinks,
                ["Фонарь.md"]
            );
            assert_eq!(fs::read_to_string(dir.join("Фонарь.md")).unwrap(), BODY);
            s.action(Cmd::Open("Фонарь.md".into()), w, cx);
            s.action(Cmd::Close, w, cx);
        }
        20 => {
            assert!(s.linked_backlinks.is_empty());
            s.action(Cmd::Open(OTHER.into()), w, cx);
            s.action(Cmd::LinkedBacklinks, w, cx);
            assert_eq!(s.linked_backlinks.len(), 1);
            s.change_setting(Setting::BackLinks, w, cx).unwrap();
            assert!(!s.enabled(&Cmd::LinkedBacklinks));
            assert!(s.linked_backlinks.is_empty());
            s.change_setting(Setting::BackLinks, w, cx).unwrap();
            eprintln!("Linked backlinks switch, restore, click, rename, close and module OK");
        }
        _ => unreachable!(),
    }
    true
}
