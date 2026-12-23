use super::{Cmd, Desk, TREE_POINTS, Window, file_tabs};
use gpui::{App, Context, point, px};
use std::{fs, path::Path};
const PATH: &str = "Sheet.base";
fn source() -> String {
    format!("\u{feff}{}", r#"filters: 'file.ext == "md"'
views:
  - type: table
    name: First
    order: [file.name, file.path, file.ext, file.folder, note.a, note.b, note.c, note.d, note.e, note.f, note.g, note.h]
  - type: table
    name: Second
"#.replace('\n',"\r\n"))
}
pub(super) fn setup(dir: &Path, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    let root = dir.join("Позиции");
    fs::create_dir(&root).unwrap();
    for i in 0..151 {
        fs::write(root.join(format!("R{i:03}.md")), "проверка").unwrap();
    }
    fs::write(root.join(PATH), source()).unwrap();
    s.apply_layout(Default::default(), w, cx);
    s.v = vault::Vault::open(&root).unwrap().into();
    s.workspace = s.v.workspace().unwrap();
    s.layouts = s.v.layouts().unwrap();
    s.recent_documents.clear();
    s.left = false;
    s.right = false;
    s.edit_note("R000.md".into(), w, cx);
    TREE_POINTS.with_borrow_mut(|p| {
        p.remove(&188520);
        p.remove(&188521);
    });
    s.action(Cmd::Open(PATH.into()), w, cx);
}
pub(super) fn ready(step: usize, s: &Desk, cx: &App) -> bool {
    let loaded = |d: &Desk| d.base.as_ref().is_some_and(|v| v.data.is_some());
    if matches!(step, 144 | 145) {
        return s
            .files_out
            .get(PATH)
            .is_some_and(|l| loaded(l.view.read(cx)));
    }
    s.files_out.is_empty() && loaded(s)
}
fn pos(s: &Desk) -> Option<vault::bases::Position> {
    s.base_states()
        .into_iter()
        .find(|t| t.path == PATH)
        .unwrap()
        .position
}
fn check(s: &Desk, scroll: [u16; 2]) {
    let p = pos(s).unwrap();
    assert_eq!((p.sort, p.page, p.scroll), (Some((0, true)), 1, scroll));
    let doc = s
        .base
        .as_ref()
        .unwrap()
        .data
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap();
    assert_eq!(doc.table.as_ref().unwrap().rows[80].path, "R070.md");
}
fn click(id: usize, w: &mut Window) {
    let at = TREE_POINTS.with_borrow(|p| p[&id]);
    w.on_next_frame(move |w, cx| super::live_click(at, false, w, cx));
}
pub(super) fn advance(
    step: usize,
    dir: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    eprintln!("Base position {step}");
    match step {
        137 => {
            s.base
                .as_ref()
                .unwrap()
                .data
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .table
                .as_ref()
                .unwrap();
            click(188520, w);
        }
        138 => {
            assert_eq!(pos(s).unwrap().sort, Some((0, false)));
            click(188520, w);
        }
        139 => {
            assert_eq!(pos(s).unwrap().sort, Some((0, true)));
            click(188521, w);
        }
        140 => {
            check(s, [0, 0]);
            s.base
                .as_ref()
                .unwrap()
                .scroll
                .set_offset(point(px(-121.), px(-184.)));
        }
        141 => {
            check(s, [121, 184]);
            s.action(Cmd::Open("R000.md".into()), w, cx);
            assert!(s.base.is_none());
            s.action(Cmd::Open(PATH.into()), w, cx);
        }
        142 => {
            check(s, [121, 184]);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
        }
        143 => {
            check(s, [121, 184]);
            super::tear::pull(s, s.file_row(s.group_tabs().len()).notes + 1, w);
        }
        144 | 145 => {
            file_tabs::check_window(s, PATH, w, cx);
            let link = &s.files_out[PATH];
            link.window
                .update(cx, |_, win, cx| {
                    link.view.update(cx, |child, cx| {
                        if step == 144 {
                            check(child, [121, 184]);
                            child
                                .base
                                .as_ref()
                                .unwrap()
                                .scroll
                                .set_offset(point(px(-155.), px(-215.)));
                            cx.notify();
                        } else {
                            check(child, [155, 215]);
                            child.action(Cmd::Popout, win, cx);
                        }
                    })
                })
                .unwrap();
        }
        146 => {
            check(s, [155, 215]);
            s.action(Cmd::Close, w, cx);
            s.action(Cmd::Reopen, w, cx);
        }
        147 => {
            check(s, [155, 215]);
            s.split_group(false, w, cx);
            s.show_base(PATH.into(), Some(1), w, cx);
        }
        148 => {
            assert_eq!(s.base.as_ref().unwrap().index, 1);
            assert!(pos(s).is_none());
            s.action(Cmd::SwitchGroup, w, cx);
        }
        149 => {
            check(s, [155, 215]);
            let root = dir.join("Позиции");
            assert_eq!(fs::read(root.join(PATH)).unwrap(), source().as_bytes());
            for i in 0..151 {
                assert_eq!(
                    fs::read(root.join(format!("R{i:03}.md"))).unwrap(),
                    "проверка".as_bytes()
                );
            }
            eprintln!("Grid Base position OK");
            return true;
        }
        _ => unreachable!(),
    }
    false
}
