use super::{Cmd, Desk, Window, empty_groups, file_tabs};
use crate::{PaneTarget, pdf};
use gpui::{App, Context, MouseButton, point, px};
use std::{fs, path::Path};

const BOARD: &str = "Карта.canvas";
const PDF: &str = "Маршрут.pdf";
const BODY: &str = r#"{"nodes":[{"id":"a","type":"text","text":"Точка","x":0,"y":0,"width":200,"height":120}],"extra":{"preserve":true}}"#;
const TAIL: &str = "![[Маршрут.pdf#page=9]]\n";
fn range() -> String {
    (1..=7)
        .map(|p| format!("![[Маршрут.pdf#page={p}]]\n\n"))
        .collect()
}

pub(super) fn setup(dir: &Path, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    s.apply_layout(Default::default(), w, cx);
    fs::write(dir.join(BOARD), BODY).unwrap();
    fs::write(dir.join(PDF), pdf::sample_pages(0, 9)).unwrap();
    fs::write(dir.join("Листы.md"), range()).unwrap();
    fs::write(dir.join("Конец.md"), TAIL).unwrap();
    s.v = vault::Vault::open(dir).unwrap().into();
    s.left = false;
    s.right = false;
    s.edit_note("Листы.md".into(), w, cx);
    s.split_group(false, w, cx);
    s.action(Cmd::OtherRead, w, cx);
    s.edit_note("Конец.md".into(), w, cx);
    s.action(Cmd::Read, w, cx);
    s.split_group(true, w, cx);
    s.edit_note("A.md".into(), w, cx);
    s.action(Cmd::Open(BOARD.into()), w, cx);
    assert!(s.board.is_some());
    assert!(s.split.as_ref().unwrap().state.reading && s.grid.branches[0].1.state.reading);
}

fn park(s: &mut Desk, path: &str, w: &mut Window, cx: &mut Context<Desk>) {
    s.apply_layout(Default::default(), w, cx);
    s.left = false;
    s.right = false;
    s.edit_note("A.md".into(), w, cx);
    s.split_group(false, w, cx);
    s.split_group(true, w, cx);
    s.split_group(true, w, cx);
    s.action(Cmd::Open(path.into()), w, cx);
    s.action(Cmd::SwitchGroup, w, cx);
    let id = s.grid.branches[0].1.mirror.entity_id();
    assert!(PaneTarget::Branch(id).focus(s, w, cx));
    assert_eq!(s.grid_file_owner(path), Some(2));
    assert_eq!(s.grid_labels(2), ["A.md", path]);
}

fn loaded(s: &Desk, path: &str, page: u32) -> bool {
    if path == PDF {
        s.pdf.dimensions(PDF, page).is_some()
    } else {
        s.board.is_some()
    }
}
fn phase(step: usize) -> (&'static str, usize) {
    if step < 127 {
        (BOARD, step - 117)
    } else {
        (PDF, step - 127)
    }
}
pub(super) fn ready(step: usize, s: &Desk, cx: &App) -> bool {
    if step == 116 {
        return [1, 2, 3, 4, 5, 9]
            .into_iter()
            .all(|p| s.pdf.dimensions(PDF, p).is_some());
    }
    let (path, i) = phase(step);
    match i {
        3..=7 => s
            .files_out
            .get(path)
            .is_some_and(|link| loaded(link.view.read(cx), path, if i == 3 { 1 } else { 3 })),
        8 | 9 => s.files_out.is_empty() && loaded(s, path, 3),
        _ => true,
    }
}
fn check(s: &Desk, path: &str, latest: bool) {
    assert_eq!(s.active_file_path().as_deref(), Some(path));
    if path == BOARD {
        let b = &s.board_states()[0];
        let expected = if latest {
            (2., [-80., 40.])
        } else {
            (1.25, [-20., 10.])
        };
        assert_eq!((b.zoom, b.pan), expected);
    } else {
        let p = &s.pdf.states()[0];
        assert_eq!((p.page, p.zoom), (3, 2));
        assert_eq!(p.scroll, if latest { [315, 149] } else { [121, 93] });
        assert_eq!(s.pdf.dimensions(PDF, 3).unwrap().2, 9);
    }
}
pub(super) fn advance(
    step: usize,
    dir: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    if step == 116 {
        assert!(s.pdf.dimensions(PDF, 6).is_none() && s.pdf.dimensions(PDF, 7).is_none());
        eprintln!("Grid PDF readers 1..5 and 9 with active Canvas OK");
        park(s, BOARD, w, cx);
        return false;
    }
    let (path, i) = phase(step);
    match i {
        0 => {
            let row = &s.grid.branches[0].1.branch_strip.scroll;
            let at = row.bounds_for_item(1).unwrap().center() + row.offset();
            assert!(row.bounds().contains(&at));
            w.on_next_frame(move |w, cx| super::live_button(at, false, MouseButton::Right, w, cx));
        }
        1 | 2 => w.on_next_frame(move |w, cx| {
            // Open in new window is last, after pinning and reference actions.
            super::scripted_key(if i == 1 { "up" } else { "enter" }, w, cx)
        }),
        3 | 4 | 6 => {
            file_tabs::check_window(s, path, w, cx);
            assert_eq!(s.grid_file_owner(path), Some(2));
            assert!(s.active_file_path().is_none());
            let link = &s.files_out[path];
            if i == 6 {
                check(link.view.read(cx), path, false);
            }
            link.window
                .update(cx, |_, other, cx| {
                    link.view.update(cx, |child, cx| {
                        if path == BOARD {
                            if i != 4 {
                                child.board.as_mut().unwrap().magnify(
                                    if i == 3 { 1.25 } else { 1.6 },
                                    point(px(80.), px(-40.)),
                                );
                            }
                        } else if i == 3 {
                            child.pdf_key("3", other, cx);
                            assert!(child.pdf_entry_key(
                                &gpui::KeyDownEvent {
                                    keystroke: gpui::Keystroke::parse("enter").unwrap(),
                                    is_held: false,
                                    prefer_character_input: false,
                                },
                                other,
                                cx
                            ));
                            assert_eq!(child.pdf.active.as_ref().unwrap().page, 3);
                            for k in ["+", "+"] {
                                child.pdf_key(k, other, cx);
                            }
                        } else {
                            let (x, y) = if i == 4 {
                                (-121., -93.)
                            } else {
                                (-315., -149.)
                            };
                            child.pdf.scroll.set_offset(point(px(x), px(y)));
                        }
                        cx.notify();
                    })
                })
                .unwrap();
        }
        5 => {
            check(s.files_out[path].view.read(cx), path, false);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert!(saved.file_windows.contains_key(path));
            s.apply_layout(saved, w, cx);
        }
        7 => {
            let link = &s.files_out[path];
            check(link.view.read(cx), path, true);
            let row = &s.grid.branches[1].1.branch_strip.scroll;
            let at =
                row.bounds_for_item(0).unwrap().center() + row.offset() - point(px(6.), px(0.));
            assert!(row.bounds().contains(&at));
            let target = w.bounds().origin + at;
            w.activate_window();
            link.window
                .update(cx, |_, child, _| {
                    empty_groups::drag(
                        point(px(55.), px(18.)),
                        target - child.bounds().origin,
                        child,
                    )
                })
                .unwrap();
        }
        8 | 9 => {
            let owner = s.grid_file_owner(path).unwrap();
            assert_eq!(s.grid_labels(owner), [path, "A.md"]);
            assert_eq!(s.grid.branches.len(), 2);
            check(s, path, true);
            if i == 8 {
                assert!(s.save_session(w, cx), "{:?}", s.layout_error);
                let saved = s.v.layouts().unwrap().last.unwrap();
                assert!(saved.file_windows.is_empty());
                s.apply_layout(saved, w, cx);
            } else {
                assert_eq!(fs::read(dir.join(BOARD)).unwrap(), BODY.as_bytes());
                assert_eq!(fs::read(dir.join(PDF)).unwrap(), pdf::sample_pages(0, 9));
                assert_eq!(fs::read(dir.join("Листы.md")).unwrap(), range().as_bytes());
                assert_eq!(fs::read(dir.join("Конец.md")).unwrap(), TAIL.as_bytes());
                assert_eq!(fs::read(dir.join("A.md")).unwrap(), b"Text");
                eprintln!(
                    "Grid document {path} inactive menu, window, drag to fourth group, restore, position and bytes OK"
                );
                if path == PDF {
                    return true;
                }
                park(s, PDF, w, cx);
            }
        }
        _ => unreachable!(),
    }
    false
}
