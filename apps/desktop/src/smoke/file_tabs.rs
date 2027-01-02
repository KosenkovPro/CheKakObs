use super::{Cmd, Desk, Window, empty_groups};
use gpui::{Context, point, px};
use std::{fs, path::Path};

pub(super) fn start(dir: &Path, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    s.apply_layout(Default::default(), w, cx);
    fs::create_dir(dir).unwrap();
    fs::write(dir.join("A.md"), "Text").unwrap();
    fs::write(dir.join("B.canvas"), "{}").unwrap();
    fs::write(
        dir.join("C.base"),
        "views:\n  - type: table\n    name: List\n",
    )
    .unwrap();
    fs::write(dir.join("D.pdf"), super::super::pdf::sample()).unwrap();
    s.v = vault::Vault::open(dir).unwrap().into();
    s.workspace = s.v.workspace().unwrap();
    s.layouts = Default::default();
    s.recent_documents.clear();
    s.left = false;
    s.right = false;
    for name in ["A.md", "B.canvas", "C.base", "D.pdf"] {
        s.action(Cmd::Open(name.into()), w, cx);
    }
    s.action(Cmd::NewTab, w, cx);
    assert_eq!(s.file_row(1).keys(), [0, 1, 2, 3, 4], "{}", s.status);
}

pub(super) fn advance(
    step: usize,
    dir: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let row = &s.strips[0].scroll;
    let drag = |i: usize, j: usize, w: &mut Window| {
        let from = row.bounds_for_item(i).unwrap().center() + row.offset();
        let other = row.bounds_for_item(j).unwrap();
        let to = point(other.left() + px(4.), other.center().y) + row.offset();
        assert!(row.bounds().contains(&from) && row.bounds().contains(&to));
        empty_groups::drag(from, to, w);
    };
    match step {
        1 => drag(4, 0, w),
        2 => {
            assert_eq!(s.file_row(1).keys(), [3, 0, 1, 2, 4]);
            drag(5, 4, w);
        }
        3 => {
            assert_eq!(s.file_row(1).keys(), [3, 0, 1, 4, 2]);
            drag(5, 3, w);
        }
        4 => {
            assert_eq!(s.file_row(1).keys(), [3, 0, 2, 1, 4]);
            s.action(Cmd::TabNumber(1), w, cx);
            assert_eq!(s.pdf.active.as_ref().unwrap().path, "D.pdf");
            s.action(Cmd::Cycle(true), w, cx);
            assert!(!s.special_view());
            s.action(Cmd::Cycle(true), w, cx);
            assert_eq!(s.base.as_ref().unwrap().path, "C.base");
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert_eq!(saved.file_slots.len(), 3);
            s.apply_layout(saved, w, cx);
            assert_eq!(s.file_row(1).keys(), [3, 0, 2, 1, 4]);
            assert_eq!(s.base.as_ref().unwrap().path, "C.base");
        }
        5 => {
            super::TREE_POINTS
                .with_borrow_mut(|p| p.retain(|&k, _| !(185000..185005).contains(&k)));
            s.action(Cmd::Stack, w, cx);
            assert!(s.is_stack(false));
            assert_eq!(
                s.spines(false).iter().map(|i| i.title).collect::<Vec<_>>(),
                [
                    "D.pdf",
                    "A.md",
                    "C.base",
                    "B.canvas",
                    super::super::stack::EMPTY_TITLE
                ]
            );
        }
        6 => {
            let (pdf, base, board) =
                super::TREE_POINTS.with_borrow(|p| (p[&185000], p[&185002], p[&185003]));
            assert_eq!(base.x - pdf.x, px(64.));
            assert!(board.x - base.x > px(150.));
            w.on_next_frame(move |w, cx| super::live_click(pdf, false, w, cx));
        }
        7 => {
            assert!(s.is_stack(false) && s.pdf.active.is_some());
            let (pdf, base) = super::TREE_POINTS.with_borrow(|p| (p[&185000], p[&185002]));
            assert!(base.x - pdf.x > px(150.));
            w.on_next_frame(move |w, cx| super::live_click(base, false, w, cx));
        }
        8 => {
            assert!(s.is_stack(false) && s.base.is_some());
            s.action(Cmd::Cycle(true), w, cx);
            assert!(s.is_stack(false) && s.board.is_some());
        }
        9 => {
            let (base, board) = super::TREE_POINTS.with_borrow(|p| (p[&185002], p[&185003]));
            assert_eq!(board.x - base.x, px(32.));
            assert!(s.save_session(w, cx));
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert!(saved.stacked);
            s.apply_layout(saved, w, cx);
            assert!(s.is_stack(false) && s.board.is_some());
            eprintln!("Mixed stack PDF and Base clicks, Canvas cycle and restore OK");
        }
        10 => {
            let (pdf, blank) = super::TREE_POINTS.with_borrow(|p| (p[&185000], p[&80204]));
            empty_groups::drag(pdf, blank + point(px(8.), px(0.)), w);
        }
        11 => {
            assert_eq!(s.file_row(1).keys(), [0, 2, 1, 4, 3]);
            assert!(s.board.is_some());
            let (blank, base) = super::TREE_POINTS.with_borrow(|p| (p[&80204], p[&185001]));
            empty_groups::drag(blank, base - point(px(8.), px(0.)), w);
        }
        12 => {
            assert_eq!(s.file_row(1).keys(), [0, 4, 2, 1, 3]);
            assert_eq!(s.empty_index(), Some(0));
            let (note, board) = super::TREE_POINTS.with_borrow(|p| (p[&185100], p[&185003]));
            empty_groups::drag(note, board + point(px(8.), px(0.)), w);
        }
        13 => {
            assert_eq!(s.file_row(1).keys(), [4, 2, 1, 0, 3]);
            assert!(!s.special_view());
            let (pdf, note) = super::TREE_POINTS.with_borrow(|p| (p[&185004], p[&185100]));
            empty_groups::drag(pdf, note + point(px(120.), px(0.)), w);
        }
        14 => {
            assert_eq!(s.file_row(1).keys(), [4, 2, 1, 0, 3]);
            assert!(s.save_session(w, cx));
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
            assert!(s.is_stack(false));
            assert_eq!(s.file_row(1).keys(), [4, 2, 1, 0, 3]);
            s.action(Cmd::Stack, w, cx);
            s.action(Cmd::TabNumber(3), w, cx);
            eprintln!(
                "Stack drag PDF after blank, blank before Base, note after Canvas, body ignored and order restored OK"
            );
            assert_eq!(s.board.as_ref().unwrap().path, "B.canvas");
            s.action(Cmd::TabNumber(1), w, cx);
            assert_eq!(s.empty_index(), Some(0));
            s.action(Cmd::TabNumber(3), w, cx);
            s.action(Cmd::Close, w, cx);
            assert_eq!(s.file_row(1).keys(), [3, 1, 0, 2]);
            assert_eq!(s.saved_file_slots().len(), 2);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.action(Cmd::Open("A.md".into()), w, cx);
            s.action(Cmd::Split(false), w, cx);
            s.action(Cmd::Open("B.canvas".into()), w, cx);
        }
        15 | 20 | 25 => {
            assert!(s.split.is_some());
            assert_eq!(s.file_row(1).keys(), [0, 1]);
            assert_eq!(s.pane_row(1, true).keys(), [0]);
            cross(s, 0, 2, w);
        }
        16 | 21 | 26 => {
            assert!(
                s.split.as_ref().unwrap().state.second_active,
                "{}",
                s.status
            );
            assert!(s.special_view());
            assert_eq!(s.file_row(1).keys(), [1, 0]);
            assert_eq!(s.pane_row(1, true).keys(), [0]);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
            assert!(s.special_view());
            assert_eq!(s.file_row(1).keys(), [1, 0]);
            s.action(Cmd::SwitchGroup, w, cx);
            assert!(!s.special_view());
            assert_eq!(s.file_row(1).keys(), [0]);
            assert_eq!(s.pane_row(1, true).keys(), [1, 0]);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert_eq!(saved.split.as_ref().unwrap().file_slots.len(), 1);
            s.apply_layout(saved, w, cx);
        }
        17 | 22 | 27 => {
            assert_eq!(s.pane_row(1, true).keys(), [1, 0]);
            let scroll = &s.strips[1].scroll;
            let file = scroll.bounds_for_item(0).unwrap().center() + scroll.offset();
            w.on_next_frame(move |w, cx| super::live_click(file, false, w, cx));
        }
        18 | 23 | 28 => {
            assert!(s.split.as_ref().unwrap().state.second_active);
            assert!(s.special_view());
            cross(s, 1, 0, w);
        }
        19 | 24 | 29 => {
            assert!(!s.split.as_ref().unwrap().state.second_active);
            assert!(s.special_view());
            assert_eq!(s.file_row(1).keys(), [1, 0]);
            assert_eq!(s.pane_row(1, true).keys(), [0]);
            s.action(Cmd::Close, w, cx);
            if step < 29 {
                s.action(
                    Cmd::Open(if step == 19 { "C.base" } else { "D.pdf" }.into()),
                    w,
                    cx,
                );
                cx.notify();
                return false;
            }
            eprintln!(
                "Two groups Canvas, Base and PDF drag both ways, inactive click and restore OK"
            );
            s.action(Cmd::Open("B.canvas".into()), w, cx);
        }
        30 => cross(s, 0, 2, w),
        31 => {
            assert!(s.board.is_some());
            s.action(Cmd::SwitchGroup, w, cx);
            assert_eq!(s.other_file_path(), Some("B.canvas"));
            s.action(Cmd::Open("C.base".into()), w, cx);
            assert!(s.base.is_some());
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert_eq!(
                saved.split.as_ref().unwrap().selected_file.as_deref(),
                Some("B.canvas")
            );
            s.apply_layout(saved, w, cx);
            super::TREE_POINTS.with_borrow_mut(|p| p.remove(&185101));
        }
        32 => {
            assert!(s.base.is_some() && s.other_file_path() == Some("B.canvas"));
            let board = super::TREE_POINTS.with_borrow(|p| p[&185101]);
            assert!(board.x > w.viewport_size().width * 0.5);
            w.on_next_frame(move |w, cx| super::live_click(board, false, w, cx));
        }
        33 => {
            assert!(s.board.is_some() && s.other_file_path() == Some("C.base"));
            s.action(Cmd::Open("D.pdf".into()), w, cx);
            assert!(s.pdf.active.is_some());
        }
        34 => {
            assert!(
                matches!(s.split.as_ref().unwrap().file.as_ref(),Some(super::super::pane_file::Preview::Base(v)) if matches!(v.data,Some(Ok(_))))
            );
            s.action(Cmd::SwitchGroup, w, cx);
            assert!(s.base.is_some() && s.other_file_path() == Some("D.pdf"));
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
            assert!(s.base.is_some() && s.other_file_path() == Some("D.pdf"));
        }
        35 => {
            assert!(
                matches!(s.split.as_ref().unwrap().file.as_ref(),Some(super::super::pane_file::Preview::Pdf(t,_)) if t.page==1)
            );
            s.action(Cmd::GroupTab("A.md".into()), w, cx);
            assert!(!s.special_view() && s.other_file_path() == Some("C.base"));
            eprintln!("Two visible files Canvas, Base and PDF, body click, switch and restore OK");
            // The note sits between Canvas and PDF. Closing it selects the
            // neighbour on its right without moving the Base in the other group.
            s.action(Cmd::Close, w, cx);
            assert!(s.group_tabs().is_empty() && s.pdf.active.is_some());
            assert_eq!(s.other_file_path(), Some("C.base"));
            s.action(Cmd::Open("B.canvas".into()), w, cx);
            assert!(s.board.is_some());
            s.action(Cmd::GroupTab("A.md".into()), w, cx);
            s.action(Cmd::Close, w, cx);
            assert!(s.tabs.is_empty() && s.base.is_some());
            assert_eq!(s.other_file_path(), Some("B.canvas"));
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert!(
                saved.tabs.is_empty()
                    && saved.empty_tabs.is_empty()
                    && saved.split.as_ref().unwrap().empty_tabs.is_empty()
            );
            s.apply_layout(saved, w, cx);
        }
        36 => {
            assert!(s.base.is_some() && s.other_file_path() == Some("B.canvas"));
            s.action(Cmd::SwitchGroup, w, cx);
            assert!(s.board.is_some() && s.other_file_path() == Some("C.base"));
            s.action(Cmd::Close, w, cx);
            assert!(s.pdf.active.is_some() && s.other_file_path() == Some("C.base"));
            s.action(Cmd::Close, w, cx);
            assert!(s.split.is_none() && s.base.is_some());
            s.action(Cmd::Open("D.pdf".into()), w, cx);
            assert!(s.enabled(&Cmd::Split(true)));
            assert!(s.enabled(&Cmd::Spread(true)));
            s.action(Cmd::Spread(true), w, cx);
            assert!(s.pdf.active.is_some() && s.other_file_path() == Some("C.base"));
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
        }
        37 => {
            assert!(s.split.as_ref().unwrap().state.down);
            assert!(s.pdf.active.is_some() && s.other_file_path() == Some("C.base"));
            s.action(Cmd::Close, w, cx);
            assert!(s.split.is_none() && s.base.is_some());
            s.action(Cmd::Spread(false), w, cx);
            s.action(Cmd::SwitchGroup, w, cx);
            assert_eq!(s.empty_index(), Some(0));
            s.action(Cmd::Open("B.canvas".into()), w, cx);
            s.action(Cmd::TabNumber(2), w, cx);
            assert_eq!(s.empty_index(), Some(0));
            s.action(Cmd::Close, w, cx);
            assert!(s.board.is_some() && s.other_file_path() == Some("C.base"));
            assert!(s.tabs.is_empty() && s.empty_tabs.is_empty());
            eprintln!(
                "File-only groups last note, last blank, PDF fallback, collapse, split down and restore OK"
            );
            super::TREE_POINTS.with_borrow_mut(|p| p.remove(&187000));
        }
        38 => {
            let button = super::TREE_POINTS.with_borrow(|p| p[&187000]);
            w.on_next_frame(move |w, cx| super::live_click(button, false, w, cx));
        }
        39 => {
            check_window(s, "B.canvas", w, cx);
            s.action(Cmd::SwitchGroup, w, cx);
            assert!(s.base.is_some());
            s.action(Cmd::Popout, w, cx);
        }
        40 => {
            check_window(s, "C.base", w, cx);
            s.action(Cmd::Open("D.pdf".into()), w, cx);
            s.action(Cmd::Popout, w, cx);
        }
        41 => {
            check_window(s, "D.pdf", w, cx);
            let link = &s.files_out["D.pdf"];
            link.window
                .update(cx, |_, other, cx| {
                    link.view.update(cx, |v, cx| v.pdf_key("+", other, cx));
                })
                .unwrap();
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert_eq!(saved.file_windows.len(), 3);
            assert_eq!(saved.pdfs[0].zoom, 1);
            s.apply_layout(saved, w, cx);
        }
        42 => {
            assert_eq!(s.files_out.len(), 3);
            for path in ["B.canvas", "C.base", "D.pdf"] {
                check_window(s, path, w, cx);
                let link = &s.files_out[path];
                link.window
                    .update(cx, |_, win, cx| {
                        link.view.update(cx, |v, cx| v.action(Cmd::Popout, win, cx));
                    })
                    .unwrap();
            }
        }
        43 => {
            assert!(s.files_out.is_empty());
            assert!(s.pdf.active.is_some());
            assert_eq!(s.pdf.states()[0].zoom, 1);
            assert!(s.save_session(w, cx));
            assert!(s.v.layouts().unwrap().last.unwrap().file_windows.is_empty());
            eprintln!(
                "File windows Canvas, Base and PDF, secondary display, zoom, restore and return OK"
            );
            s.action(Cmd::Popout, w, cx);
        }
        44 => {
            check_window(s, "D.pdf", w, cx);
            let link = &s.files_out["D.pdf"];
            let scroll = &s.strips[1].scroll;
            let row = s.pane_row(0, true);
            let i = row
                .order
                .iter()
                .position(|&id| row.file(id).is_some())
                .unwrap();
            let target =
                w.bounds().origin + scroll.bounds_for_item(i).unwrap().center() + scroll.offset()
                    - point(px(6.), px(0.));
            w.activate_window();
            link.window
                .update(cx, |_, other, _| {
                    empty_groups::drag(
                        point(px(55.), px(18.)),
                        target - other.bounds().origin,
                        other,
                    )
                })
                .unwrap();
        }
        45 => {
            assert!(s.files_out.is_empty());
            assert!(s.split.as_ref().unwrap().state.second_active);
            assert!(s.pdf.active.is_some());
            assert_eq!(s.pdf.states()[0].zoom, 1);
            let expected = vec![("D.pdf".to_string(), 0), ("B.canvas".to_string(), 0)];
            assert_eq!(s.group_file_slots(false), expected);
            assert_eq!(s.group_file_slots(true), vec![("C.base".into(), 0)]);
            assert!(s.save_session(w, cx));
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert!(saved.file_windows.is_empty());
            s.apply_layout(saved, w, cx);
            assert_eq!(s.group_file_slots(false), expected);
            assert_eq!(s.pdf.states()[0].zoom, 1);
            eprintln!("File windows drag PDF before Canvas in inactive group, zoom and restore OK");
            assert_eq!(fs::read(dir.join("B.canvas")).unwrap(), b"{}");
            assert_eq!(
                fs::read(dir.join("C.base")).unwrap(),
                b"views:\n  - type: table\n    name: List\n"
            );
            assert_eq!(
                fs::read(dir.join("D.pdf")).unwrap(),
                super::super::pdf::sample()
            );
            assert_eq!(fs::read(dir.join("A.md")).unwrap(), b"Text");
            eprintln!("Mixed Markdown, Canvas, Bases, PDF, blank drag, keys, restore and bytes OK");
            shared_note(dir, s, w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.action(Cmd::Open("B.canvas".into()), w, cx);
            s.action(Cmd::Split(false), w, cx);
            assert!(s.shared_file("B.canvas"));
            s.board.as_mut().unwrap().zoom = 2.;
            super::TREE_POINTS.with_borrow_mut(|p| p.remove(&185101));
        }
        46 => {
            let board = super::TREE_POINTS.with_borrow(|p| p[&185101]);
            assert!(board.x > w.viewport_size().width * 0.5);
            w.on_next_frame(move |w, cx| super::live_click(board, false, w, cx));
        }
        47 => {
            assert!(s.split.as_ref().unwrap().state.second_active);
            assert_eq!(s.board.as_ref().unwrap().zoom, 1.);
            assert_eq!(s.group_file_slots(false), s.group_file_slots(true));
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
            assert!(
                matches!(s.split.as_ref().unwrap().file.as_ref(),Some(super::super::pane_file::Preview::Board(b)) if b.zoom==2.)
            );
            s.action(Cmd::Close, w, cx);
            assert!(s.split.is_none());
            assert_eq!(s.board.as_ref().unwrap().zoom, 2.);
            assert_eq!(s.boards.len(), 1);
            s.action(Cmd::Close, w, cx);
            s.action(Cmd::Open("D.pdf".into()), w, cx);
            s.action(Cmd::Split(true), w, cx);
            s.pdf_key("+", w, cx);
            s.action(Cmd::SwitchGroup, w, cx);
            assert_eq!(s.pdf.states()[0].zoom, 0);
            assert!(s.split.as_ref().unwrap().state.down);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
        }
        48 => {
            assert!(
                matches!(s.split.as_ref().unwrap().file.as_ref(),Some(super::super::pane_file::Preview::Pdf(_,p)) if p.zoom==1)
            );
            s.action(Cmd::SwitchGroup, w, cx);
            assert_eq!(s.pdf.states()[0].zoom, 1);
            s.action(Cmd::MergeGroups, w, cx);
            assert!(s.split.is_none());
            assert_eq!(s.pdf.states().len(), 1);
            assert_eq!(s.pdf.states()[0].zoom, 1);
            s.action(Cmd::Close, w, cx);
            let views = b"views:
  - type: table
    name: First
  - type: table
    name: Second
";
            fs::write(dir.join("Pair.base"), views).unwrap();
            s.v = vault::Vault::open(dir).unwrap().into();
            s.action(Cmd::Open("A.md".into()), w, cx);
            s.action(Cmd::Open("Pair.base".into()), w, cx);
            s.action(Cmd::Split(false), w, cx);
            s.show_base("Pair.base".into(), Some(1), w, cx);
            s.action(Cmd::SwitchGroup, w, cx);
            assert_eq!(s.base.as_ref().unwrap().index, 0);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
        }
        49 => {
            assert!(
                matches!(s.split.as_ref().unwrap().file.as_ref(),Some(super::super::pane_file::Preview::Base(b)) if b.index==1)
            );
            s.action(Cmd::SwitchGroup, w, cx);
            assert_eq!(s.base.as_ref().unwrap().index, 1);
            s.action(Cmd::Close, w, cx);
            assert_eq!(s.other_file_path(), Some("Pair.base"));
            assert!(!s.shared_file("Pair.base"));
            assert_eq!(s.group_file_slots(false).len(), 0);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            assert_eq!(
                fs::read(dir.join("Pair.base")).unwrap(),
                b"views:
  - type: table
    name: First
  - type: table
    name: Second
"
            );
            assert_eq!(fs::read(dir.join("B.canvas")).unwrap(), b"{}");
            assert_eq!(
                fs::read(dir.join("D.pdf")).unwrap(),
                super::super::pdf::sample()
            );
            eprintln!(
                "Shared files Canvas, PDF, Bases independent views, click, switch, close, merge, restore and bytes OK"
            );
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.open("A.md".into(), w, cx);
            s.action(Cmd::Split(false), w, cx);
            s.action(Cmd::Split(true), w, cx);
            s.open("Pair.md".into(), w, cx);
            s.action(Cmd::SwitchGroup, w, cx);
            s.action(Cmd::Split(true), w, cx);
            assert_eq!(s.grid.branches.len(), 2);
            s.grid.branches[0].1.state.ratio = 565;
            super::TREE_POINTS.with_borrow_mut(|p| p.remove(&188100));
        }
        50 => {
            let tab = super::TREE_POINTS.with_borrow(|p| p[&188100]);
            assert!(
                tab.x < w.viewport_size().width * 0.5 && tab.y > w.viewport_size().height * 0.5,
                "{tab:?}"
            );
            w.on_next_frame(move |w, cx| super::live_click(tab, false, w, cx));
        }
        51 => {
            let grid = s.capture_grid(cx).unwrap();
            assert_eq!(grid.order, [2, 1, 0, 3]);
            assert_eq!(grid.branches[0].1.selected, "Pair.md");
            assert_eq!(s.tabs[s.active].n.path, "A.md");
            let editor = s.tabs[s.active].e.clone();
            editor.update(cx, |e, cx| e.set_value("Текст", w, cx));
            s.sync_mirror(w, cx);
            assert_eq!(
                s.grid.branches[1].1.mirror.read(cx).value().as_ref(),
                "Текст"
            );
            assert_eq!(fs::read(dir.join("A.md")).unwrap(), b"Text");
            editor.update(cx, |e, cx| e.set_value("Text", w, cx));
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert_eq!(saved.grid.as_ref().unwrap().branches[0].1.ratio, 565);
            s.apply_layout(saved, w, cx);
        }
        52 => {
            assert_eq!(s.grid.branches.len(), 2);
            assert_eq!(s.tabs.len(), 2);
            assert_eq!(s.capture_grid(cx).unwrap().order, [2, 1, 0, 3]);
            s.action(Cmd::Close, w, cx);
            assert_eq!(s.grid.branches.len(), 1);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
            s.action(Cmd::NextGroup, w, cx);
            s.action(Cmd::NextGroup, w, cx);
            assert_eq!(s.tabs[s.active].n.path, "Pair.md");
            s.action(Cmd::Close, w, cx);
            assert_eq!(s.tabs[s.active].n.path, "A.md");
            s.action(Cmd::Close, w, cx);
            assert!(s.grid.branches.is_empty() && s.split.is_some());
            s.action(Cmd::MergeGroups, w, cx);
            assert!(s.split.is_none() && s.tabs.len() == 1);
            assert!(s.save_session(w, cx));
            assert!(s.v.layouts().unwrap().last.unwrap().grid.is_none());
            assert_eq!(fs::read(dir.join("A.md")).unwrap(), b"Text");
            assert_eq!(
                fs::read_to_string(dir.join("Pair.md")).unwrap(),
                "Другой документ"
            );
            eprintln!(
                "Four groups nested resize, shared text, click, cycle, close, merge, restore and bytes OK"
            );
            s.apply_layout(Default::default(), w, cx);
            s.action(Cmd::Open("B.canvas".into()), w, cx);
            s.action(Cmd::Split(false), w, cx);
            s.action(Cmd::Split(true), w, cx);
            s.board.as_mut().unwrap().zoom = 2.;
            s.action(Cmd::NextGroup, w, cx);
            assert_eq!(s.board.as_ref().unwrap().zoom, 1.);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
        }
        53 => {
            s.action(Cmd::NextGroup, w, cx);
            s.action(Cmd::NextGroup, w, cx);
            assert_eq!(s.board.as_ref().unwrap().zoom, 2.);
            s.open("A.md".into(), w, cx);
            s.action(Cmd::Open("C.base".into()), w, cx);
            s.open("A.md".into(), w, cx);
            s.action(Cmd::CloseOthers, w, cx);
            assert!(s.bases.is_empty());
            assert!(s.group_file_slots(false).is_empty());
            assert_eq!(s.other_file_path(), Some("B.canvas"));
            assert!(s.grid.file("B.canvas").is_some());
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
            assert_eq!(s.other_file_path(), Some("B.canvas"));
            s.action(Cmd::NextGroup, w, cx);
            assert_eq!(s.board.as_ref().unwrap().zoom, 1.);
            eprintln!(
                "Close others preserves both sibling Canvas views and removes only local Base OK"
            );
            s.action(Cmd::MergeGroups, w, cx);
            assert_eq!(s.boards.len(), 1);
            s.apply_layout(Default::default(), w, cx);
            s.action(Cmd::NewTab, w, cx);
            s.action(Cmd::Split(true), w, cx);
            s.action(Cmd::Split(false), w, cx);
            s.action(Cmd::NextGroup, w, cx);
            assert_eq!(s.empty_index(), Some(0));
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
            s.action(Cmd::MergeGroups, w, cx);
            assert_eq!(s.empty_tabs.len(), 3);
            eprintln!("Nested Canvas zoom, pathless tabs, switch, restore and merge OK");
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.open("A.md".into(), w, cx);
            s.action(Cmd::Split(false), w, cx);
            s.action(Cmd::Split(true), w, cx);
            s.open("Pair.md".into(), w, cx);
            s.action(Cmd::SwitchGroup, w, cx);
            s.action(Cmd::Open("B.canvas".into()), w, cx);
            s.action(Cmd::Split(true), w, cx);
            s.action(Cmd::Open("D.pdf".into()), w, cx);
            s.pdf_key("+", w, cx);
            s.action(Cmd::NewTab, w, cx);
        }
        54 => {
            assert_eq!(s.grid_labels(1), ["A.md", "B.canvas", "D.pdf", "_"]);
            assert_eq!(s.grid_labels(2), ["A.md"]);
            grid_drag(s, (1, 3), (2, 0), true, w);
        }
        55 => {
            assert_eq!(s.grid_labels(0), ["A.md", "_"]);
            assert_eq!(s.empty_index(), Some(0));
            assert_eq!(s.grid_labels(2), ["A.md", "Pair.md"]);
            assert_eq!(s.grid_labels(3), ["B.canvas"]);
            grid_drag(s, (2, 1), (3, 0), true, w);
        }
        56 => {
            assert_eq!(s.grid_labels(1), ["B.canvas", "Pair.md"]);
            assert_eq!(s.tabs[s.active].n.path, "Pair.md");
            assert_eq!(s.grid_labels(3), ["A.md", "B.canvas", "D.pdf"]);
            grid_drag(s, (3, 2), (1, 1), false, w);
        }
        57 => {
            assert_eq!(s.grid_labels(1), ["B.canvas", "D.pdf", "Pair.md"]);
            assert_eq!(s.pdf.states()[0].zoom, 1);
            assert!(s.pdf.active.is_some());
            assert_eq!(s.grid_labels(2), ["A.md", "_"]);
            grid_drag(s, (1, 0), (2, 1), false, w);
        }
        58 => {
            assert_eq!(s.grid_labels(0), ["A.md", "B.canvas", "_"]);
            assert!(s.board.is_some());
            assert_eq!(s.grid_labels(3), ["A.md"]);
            assert_eq!(s.grid_labels(2), ["A.md", "B.canvas"]);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
        }
        59 => {
            assert_eq!(s.grid_labels(0), ["A.md", "B.canvas", "_"]);
            assert_eq!(s.grid_labels(3), ["A.md"]);
            grid_drag(s, (3, 0), (2, 1), true, w);
        }
        60 => {
            assert_eq!(s.grid.branches.len(), 1);
            assert_eq!(s.grid_labels(1), ["B.canvas", "A.md"]);
            assert_eq!(s.grid_labels(2), ["D.pdf", "Pair.md"]);
            grid_drag(s, (2, 0), (2, 1), true, w);
        }
        61 => {
            assert_eq!(s.grid_labels(0), ["Pair.md", "D.pdf"]);
            assert_eq!(s.grid_labels(2), ["A.md", "B.canvas", "_"]);
            assert_eq!(s.grid_labels(1), ["B.canvas", "A.md"]);
            grid_drag(s, (2, 2), (1, 0), false, w);
        }
        62 => {
            assert_eq!(s.grid_labels(1), ["_", "B.canvas", "A.md"]);
            assert_eq!(s.empty_index(), Some(0));
            assert_eq!(s.grid_labels(0), ["A.md", "B.canvas"]);
            assert_eq!(s.grid_labels(2), ["Pair.md", "D.pdf"]);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
            assert_eq!(s.grid_labels(1), ["_", "B.canvas", "A.md"]);
            assert_eq!(s.grid_labels(2), ["Pair.md", "D.pdf"]);
            assert_eq!(s.tabs.len(), 2);
            assert_eq!(fs::read(dir.join("A.md")).unwrap(), b"Text");
            assert_eq!(
                fs::read_to_string(dir.join("Pair.md")).unwrap(),
                "Другой документ"
            );
            assert_eq!(fs::read(dir.join("B.canvas")).unwrap(), b"{}");
            assert_eq!(
                fs::read(dir.join("D.pdf")).unwrap(),
                super::super::pdf::sample()
            );
            eprintln!(
                "Grid drag active, inactive, branch to branch, reorder, PDF zoom, duplicate merge, collapse, restore and bytes OK"
            );
            s.apply_layout(Default::default(), w, cx);
            fs::write(dir.join("Reader.md"), READER).unwrap();
            s.v = vault::Vault::open(dir).unwrap().into();
            s.left = false;
            s.right = false;
            s.open("Reader.md".into(), w, cx);
            s.action(Cmd::Read, w, cx);
            assert!(s.preview());
            s.action(Cmd::Split(false), w, cx);
            s.action(Cmd::Split(true), w, cx);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
        }
        63 => {
            let p = &s.grid.branches[0].1;
            assert!(p.state.reading && p.page[0].heading && p.page[0].text.contains("Заголовок"));
            assert_eq!(fold(&p.page), Some(false));
            let i = p.page.iter().position(|l| l.callout.is_some()).unwrap();
            click_reader(s, i, w);
        }
        64 => {
            assert_eq!(fold(&s.grid.branches[0].1.page), Some(true));
            assert_eq!(fold(&s.page), Some(false));
            assert_eq!(fold(&s.split.as_ref().unwrap().page), Some(false));
            click_reader(s, 0, w);
        }
        65 => {
            assert_eq!(
                fold(&s.page),
                Some(true),
                "branch={:?}, secondary={:?}, selection={}",
                fold(&s.grid.branches[0].1.page),
                fold(&s.split.as_ref().unwrap().page),
                s.grid.branches[0]
                    .1
                    .selection
                    .active(&s.grid.branches[0].1.embeds.sources)
            );
            assert_eq!(fold(&s.grid.branches[0].1.page), Some(false));
            let i = s.grid.branches[0]
                .1
                .page
                .iter()
                .position(|l| !l.spans.is_empty())
                .unwrap();
            click_reader(s, i, w);
        }
        66 => {
            assert_eq!(s.tabs[s.active].n.path, "Pair.md", "{}", s.status);
            assert_eq!(s.grid.branches[0].1.state.selected, "Reader.md");
            assert_eq!(s.split.as_ref().unwrap().state.selected, "Reader.md");
            assert_eq!(fold(&s.split.as_ref().unwrap().page), Some(true));
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.open("A.md".into(), w, cx);
            s.action(Cmd::Split(false), w, cx);
            s.action(Cmd::NewTab, w, cx);
            s.action(Cmd::Split(false), w, cx);
            s.recent_documents = vec!["Pair.md".into()];
            super::TREE_POINTS.with_borrow_mut(|p| p.remove(&188200));
        }
        67 => {
            assert_eq!(s.grid.branches[0].1.state.empty_tabs, [true]);
            let button = super::TREE_POINTS.with_borrow(|p| p[&188200]);
            w.on_next_frame(move |w, cx| super::live_click(button, false, w, cx));
        }
        68 => {
            assert_eq!(s.tabs[s.active].n.path, "Pair.md", "{}", s.status);
            assert_eq!(s.split.as_ref().unwrap().state.empty_tabs, [true]);
            assert_eq!(s.grid.branches[0].1.state.selected, "A.md");
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
            assert_eq!(s.tabs[s.active].n.path, "Pair.md");
            assert_eq!(s.split.as_ref().unwrap().state.empty_tabs, [true]);
            assert_eq!(fs::read(dir.join("Reader.md")).unwrap(), READER.as_bytes());
            assert_eq!(
                fs::read_to_string(dir.join("Pair.md")).unwrap(),
                "Другой документ"
            );
            eprintln!(
                "Grid reader heading, independent fold, focus, wiki link, recent note, restore and bytes OK"
            );
            assert!(s.workspace.header);
            assert!(!s.grid.branches[0].1.state.reading);
            click_tool(188302, w);
        }
        69 => {
            let p = &s.grid.branches[0].1;
            assert!(p.state.reading && p.page.iter().any(|l| l.text == "Text"));
            assert_eq!(s.tabs[s.active].n.path, "Pair.md");
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
            assert!(s.grid.branches[0].1.state.reading);
            s.workspace.header = false;
            super::TREE_POINTS.with_borrow_mut(|p| p.remove(&188302));
        }
        70 => click_tool(188302, w),
        71 => {
            assert!(!s.grid.branches[0].1.state.reading);
            assert_eq!(s.tabs[s.active].n.path, "Pair.md");
            s.workspace.header = true;
            s.grid.branches[0].1.state.back = vec!["Reader.md".into()];
            s.back = vec!["A.md".into()];
        }
        72 => click_tool(188312, w),
        73 => {
            assert_eq!(s.tabs[s.active].n.path, "Reader.md", "{}", s.status);
            assert_eq!(
                s.ahead.iter().map(vault::Visit::path).collect::<Vec<_>>(),
                ["A.md"]
            );
            assert_eq!(
                s.split
                    .as_ref()
                    .unwrap()
                    .state
                    .back
                    .iter()
                    .map(vault::Visit::path)
                    .collect::<Vec<_>>(),
                ["A.md"]
            );
            s.action(Cmd::SwitchGroup, w, cx);
            assert_eq!(s.tabs[s.active].n.path, "Pair.md");
        }
        74 => click_tool(188413, w),
        75 => {
            assert_eq!(s.tabs[s.active].n.path, "A.md");
            assert_eq!(
                s.back.iter().map(vault::Visit::path).collect::<Vec<_>>(),
                ["Reader.md"]
            );
            assert_eq!(s.split.as_ref().unwrap().state.selected, "Pair.md");
            click_tool(188402, w);
        }
        76 => {
            assert!(s.split.as_ref().unwrap().state.reading);
            assert_eq!(s.tabs[s.active].n.path, "A.md");
            assert!(!s.tab_menu);
            click_tool(188415, w);
        }
        77 => {
            assert_eq!(s.tabs[s.active].n.path, "Pair.md");
            assert!(s.preview() && s.tab_menu);
            s.action(Cmd::Menu, w, cx);
            assert_eq!(fs::read(dir.join("Reader.md")).unwrap(), READER.as_bytes());
            assert_eq!(fs::read(dir.join("A.md")).unwrap(), b"Text");
            assert_eq!(
                fs::read_to_string(dir.join("Pair.md")).unwrap(),
                "Другой документ"
            );
            eprintln!(
                "Grid headers branch reading, hidden tools, independent history, sibling mode and menu, restore and bytes OK"
            );
            s.apply_layout(Default::default(), w, cx);
            fs::write(dir.join("Draft.md"), raw_draft("Исходник")).unwrap();
            fs::write(dir.join("Fragment.md"), "Маячок один").unwrap();
            s.v = vault::Vault::open(dir).unwrap().into();
            s.left = false;
            s.right = false;
            s.open("A.md".into(), w, cx);
            s.split_group(false, w, cx);
            s.open("Draft.md".into(), w, cx);
            s.action(Cmd::Read, w, cx);
            s.split_group(true, w, cx);
            s.action(Cmd::Read, w, cx);
            s.open("Pair.md".into(), w, cx);
            assert!(s.grid.branches[0].1.state.reading);
            assert_eq!(s.grid.branches[0].1.state.selected, "Draft.md");
            fs::write(dir.join("Draft.md"), raw_draft("Чистая правка")).unwrap();
            assert!(s.sync(w, cx));
            let page = &s.grid.branches[0].1.page;
            assert!(page[0].text.contains("Чистая правка"));
            assert!(
                page.iter()
                    .any(|l| l.depth > 0 && l.text.contains("Маячок один"))
            );
        }
        78 => {
            let query = s.grid.branches[0].1.embeds.blocks.result(0).unwrap();
            assert_eq!(query.files, 1);
            assert_eq!(query.groups[0].path, "Fragment.md");
            s.open("Draft.md".into(), w, cx);
            assert!(!s.preview());
            let e = s.tabs[s.active].e.clone();
            e.update(cx, |ed, cx| {
                ed.set_value(draft_text("Локальная версия"), w, cx)
            });
            fs::write(dir.join("Draft.md"), raw_draft("Версия с диска")).unwrap();
            assert!(!s.sync(w, cx));
            assert!(s.tabs[s.active].conflict.is_some() && s.tabs[s.active].draft.is_some());
            s.reload_page(cx);
            assert!(
                s.grid.branches[0].1.page[0]
                    .text
                    .contains("Локальная версия")
            );
        }
        79 => {
            fs::write(dir.join("Fragment.md"), "Маячок два").unwrap();
            s.poll_readers(cx);
        }
        80 => {
            let p = &s.grid.branches[0].1;
            assert!(p.page[0].text.contains("Локальная версия"));
            assert!(
                p.page
                    .iter()
                    .any(|l| l.depth > 0 && l.text.contains("Маячок два"))
            );
            assert_eq!(
                p.embeds.blocks.result(0).unwrap().groups[0].path,
                "Fragment.md"
            );
            assert_eq!(p.page[0].task.as_ref().unwrap().path, "Draft.md");
            click_reader(s, 0, w);
        }
        81 => {
            let t = &s.tabs[s.active];
            assert_eq!(
                t.e.read(cx).value().as_ref(),
                draft_text("Локальная версия")
            );
            assert!(t.conflict.is_some() && t.draft.is_some());
            assert!(!s.preview());
            assert_eq!(
                fs::read(dir.join("Draft.md")).unwrap(),
                raw_draft("Версия с диска").as_bytes()
            );
            s.keep_both(w, cx);
        }
        82 => {
            let copy = &s.tabs[s.active].n.path;
            assert_ne!(copy, "Draft.md");
            assert_eq!(
                fs::read(dir.join(copy)).unwrap(),
                raw_draft("Локальная версия").as_bytes()
            );
            let p = &s.grid.branches[0].1;
            assert_eq!(&p.state.selected, copy);
            assert_eq!(&p.page[0].task.as_ref().unwrap().path, copy);
            click_reader(s, 0, w);
        }
        83 => {
            assert!(s.preview(), "{}", s.status);
            let copy = &s.tabs[s.active].n.path;
            assert_ne!(copy, "Draft.md");
            assert!(
                s.page[0].task.as_ref().unwrap().done,
                "Toggle failed: {}",
                s.status
            );
            assert_eq!(
                fs::read(dir.join(copy)).unwrap(),
                raw_draft("Локальная версия")
                    .replace("[ ]", "[x]")
                    .as_bytes()
            );
            assert_eq!(
                fs::read(dir.join("Draft.md")).unwrap(),
                raw_draft("Версия с диска").as_bytes()
            );
            assert_eq!(
                fs::read_to_string(dir.join("Fragment.md")).unwrap(),
                "Маячок два"
            );
            assert!(s.page[0].task.as_ref().unwrap().done);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            eprintln!(
                "Grid clean external edit, embedded query, conflict draft refresh, blocked task and copy-only toggle BOM CRLF OK"
            );
            s.apply_layout(Default::default(), w, cx);
            for (file, body) in MEDIA_FILES {
                fs::write(dir.join(file), body).unwrap();
            }
            s.v = vault::Vault::open(dir).unwrap().into();
            setup_media(s, "Gallery.canvas", w, cx);
        }
        84 | 86 => {
            let file = if step == 84 {
                "Gallery.canvas"
            } else {
                "Gallery.base"
            };
            assert_eq!(s.active_file_path().as_deref(), Some(file));
            assert_eq!(s.pictures.dimensions("cover.svg"), Some((70, 35)));
            assert_eq!(s.pictures.dimensions("read.svg"), Some((60, 30)));
            assert_eq!(s.pictures.dimensions("live.svg"), Some((50, 25)));
            assert!(s.pictures.dimensions("hidden.svg").is_none());
            let media = &s.grid.branches[0].1.live.1;
            let pos = if step == 84 {
                let areas = media.pictures.areas.borrow();
                let (bounds, path) = areas.first().unwrap();
                assert_eq!(&**path, "live.svg");
                bounds.center()
            } else {
                media.cards.first_task().unwrap()
            };
            w.on_next_frame(move |w, cx| super::live_click(pos, false, w, cx));
        }
        85 => {
            assert_eq!(s.zoom.as_deref(), Some("live.svg"), "{}", s.status);
            assert_eq!(s.tabs[s.active].n.path, "Media.md");
            assert_eq!(s.other_file_path(), Some("Gallery.canvas"));
            s.show_picture(None, w, cx);
            s.apply_layout(Default::default(), w, cx);
            setup_media(s, "Gallery.base", w, cx);
        }
        87 => {
            assert_eq!(s.tabs[s.active].n.path, "Media.md", "{}", s.status);
            assert_eq!(s.other_file_path(), Some("Gallery.base"));
            assert!(s.active_file_path().is_none());
            for (file, body) in MEDIA_FILES {
                let expected = if file == "Job.md" {
                    body.replace("[ ]", "[x]")
                } else {
                    body.to_owned()
                };
                assert_eq!(
                    fs::read(dir.join(file)).unwrap(),
                    expected.as_bytes(),
                    "{file}"
                );
            }
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            eprintln!(
                "Grid Canvas and Bases cover, reading and live pictures, hidden image excluded, zoom, embedded task and bytes OK"
            );
            s.apply_layout(Default::default(), w, cx);
            fs::write(dir.join("Source.md"), external_task("Начальная")).unwrap();
            fs::write(dir.join("Host.md"), HOST).unwrap();
            s.v = vault::Vault::open(dir).unwrap().into();
            s.left = false;
            s.right = false;
            s.edit_note("Host.md".into(), w, cx);
            s.split_group(false, w, cx);
            s.action(Cmd::OtherRead, w, cx);
            s.split_group(true, w, cx);
            s.edit_note("Source.md".into(), w, cx);
            assert_eq!(s.grid.branches[0].1.state.selected, "Host.md");
            assert!(s.split.as_ref().unwrap().state.reading);
        }
        88 => {
            // Force a conflict before the next autosave tick. No snapshot here
            // may get its text from the external version instead of the editor.
            replace_task(s, "Черновая", w, cx);
            fs::write(dir.join("Source.md"), external_task("Внешняя")).unwrap();
            assert!(!s.sync(w, cx));
        }
        89 => {
            assert!(s.tabs[s.active].conflict.is_some());
            replace_task(s, "Промежуточная", w, cx);
            replace_task(s, "Последняя", w, cx);
        }
        90 => {
            let p = &s.grid.branches[0].1;
            let at = p.live.1.cards.first_task().unwrap();
            w.on_next_frame(move |w, cx| super::live_click(at, false, w, cx));
        }
        91 => {
            let t = &s.tabs[s.active];
            assert_eq!(t.n.path, "Source.md");
            assert!(t.conflict.is_some() && t.draft.is_some());
            assert_eq!(t.e.read(cx).value().as_ref(), "- [ ] Последняя\n");
            assert_eq!(
                fs::read_to_string(dir.join("Source.md")).unwrap(),
                external_task("Внешняя")
            );
            s.keep_both(w, cx);
        }
        92 => {
            assert_ne!(s.tabs[s.active].n.path, "Source.md");
            let copy = &s.tabs[s.active].n.path;
            assert_eq!(
                fs::read_to_string(dir.join(copy)).unwrap(),
                external_task("Последняя")
            );
            assert_eq!(
                fs::read_to_string(dir.join("Source.md")).unwrap(),
                external_task("Внешняя")
            );
            assert_eq!(fs::read_to_string(dir.join("Host.md")).unwrap(), HOST);
            assert!(!s.grid.branches[0].1.live.card_text_contains("Последняя"));
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            eprintln!(
                "Grid open embed drafts reading and live, latest edit, conflict click, keep both retarget and BOM CRLF OK"
            );
            s.apply_layout(Default::default(), w, cx);
            fs::write(dir.join("Поиск.md"), QUERIES).unwrap();
            for i in 0..11 {
                fs::write(dir.join(format!("GridFind{i:02}.md")), "Отметка").unwrap();
            }
            s.v = vault::Vault::open(dir).unwrap().into();
            s.left = false;
            s.right = false;
            s.edit_note("Поиск.md".into(), w, cx);
            s.action(Cmd::Read, w, cx);
            s.split_group(false, w, cx);
            s.split_group(true, w, cx);
            assert!(
                s.preview()
                    && s.split.as_ref().unwrap().state.reading
                    && s.grid.branches[0].1.state.reading
            );
            super::TREE_POINTS.with_borrow_mut(|p| p.remove(&188510));
        }
        93 => {
            verify_queries(s, 11, false);
            click_tool(188510, w);
        }
        94 => {
            verify_queries(s, 11, true);
            s.reload_page(cx);
        }
        95 => {
            verify_queries(s, 11, true);
            fs::write(dir.join("GridFind10.md"), "Удалено").unwrap();
        }
        96 => {
            verify_queries(s, 10, false);
            fs::write(dir.join("GridFind10.md"), "Отметка").unwrap();
        }
        97 => {
            verify_queries(s, 11, false);
            let p = &s.grid.branches[0].1;
            let hit = &p.embeds.blocks.result(1).unwrap().groups[0];
            s.follow_query(
                crate::PaneTarget::Branch(p.mirror.entity_id()),
                hit.path.clone(),
                Some(hit.lines[0].row),
                w,
                cx,
            );
            assert_eq!(s.tabs[s.active].n.path, "GridFind00.md");
            assert_eq!(fs::read(dir.join("Поиск.md")).unwrap(), QUERIES.as_bytes());
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            eprintln!(
                "Grid queries three readers, two blocks, page click, reload, shrink, regrow and follow OK"
            );
            super::linked_conflicts::setup(dir, s, w, cx);
        }
        98..=106 => {
            if super::linked_conflicts::advance(step, dir, s, w, cx) {
                super::base_windows::setup(s, w, cx);
            }
        }
        107..=115 => {
            if super::base_windows::advance(step, dir, s, w, cx) {
                super::document_windows::setup(dir, s, w, cx);
            }
        }
        116..=136 => {
            if super::document_windows::advance(step, dir, s, w, cx) {
                super::base_position::setup(dir, s, w, cx);
            }
        }
        137..=149 => {
            if super::base_position::advance(step, dir, s, w, cx) {
                super::tear::setup(s, w, cx);
            }
        }
        150..=158 => {
            if super::tear::advance(step, s, w, cx) {
                super::window_conflicts::setup(dir, s, w, cx);
            }
        }
        159..=170 => {
            if super::window_conflicts::advance(step, dir, s, w, cx) {
                super::sidebar_pins::setup(dir, s, w, cx);
            }
        }
        171..=214 => {
            if super::sidebar_pins::advance(step, dir, s, w, cx) {
                return true;
            }
        }
        _ => unreachable!(),
    }
    cx.notify();
    false
}

const QUERIES: &str = "\u{feff}~~~query\r\nfile:GridFind Отметка\r\n~~~\r\n\r\n~~~query\r\nfile:GridFind00 Отметка\r\n~~~\r\n";
fn query_views(s: &Desk) -> [&crate::query_blocks::Blocks; 3] {
    [
        &s.embeds.blocks,
        &s.split.as_ref().unwrap().embeds.blocks,
        &s.grid.branches[0].1.embeds.blocks,
    ]
}
fn verify_queries(s: &Desk, files: usize, second: bool) {
    for (i, b) in query_views(s).into_iter().enumerate() {
        let first = b.result(0).unwrap();
        assert_eq!(first.files, files);
        assert_eq!(
            first.groups[0].path,
            if i == 2 && second {
                "GridFind10.md"
            } else {
                "GridFind00.md"
            }
        );
        let other = b.result(1).unwrap();
        assert_eq!(other.files, 1);
        assert_eq!(other.groups[0].path, "GridFind00.md");
    }
}
const HOST: &str = "Вид\n\n![[Source]]\n";
fn external_task(label: &str) -> String {
    format!("\u{feff}- [ ] {label}\r\n")
}
fn replace_task(s: &Desk, label: &str, w: &mut Window, cx: &mut Context<Desk>) {
    s.tabs[s.active].e.update(cx, |ed, cx| {
        ed.set_selected_range(0..ed.text().len(), cx);
        ed.replace(format!("- [ ] {label}\n"), w, cx);
    });
}
const MEDIA_FILES: [(&str, &str); 10] = [
    ("Media.md", "Начало\n\n![[live.svg]]\n\n![[Job]]\n"),
    ("Still.md", "Чтение\n\n![[read.svg]]\n"),
    ("Hidden.md", "За вкладкой\n\n![[hidden.svg]]\n"),
    ("Job.md", "\u{feff}- [ ] Диагностика\r\n"),
    (
        "cover.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="70" height="35"><rect width="70" height="35" fill="green"/></svg>"#,
    ),
    (
        "read.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="30"><rect width="60" height="30" fill="blue"/></svg>"#,
    ),
    (
        "live.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="25"><rect width="50" height="25" fill="orange"/></svg>"#,
    ),
    (
        "hidden.svg",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="55" height="25"/>"#,
    ),
    (
        "Gallery.canvas",
        r#"{"nodes":[{"id":"a","type":"file","file":"cover.svg","x":0,"y":0,"width":200,"height":120}]}"#,
    ),
    (
        "Gallery.base",
        r#"filters: 'file.ext == "md"'
formulas:
  фон: '"[[cover.svg]]"'
views:
  - type: cards
    name: Галерея
    image: formula.фон
    order: [file.name]
"#,
    ),
];
fn setup_media(s: &mut Desk, file: &str, w: &mut Window, cx: &mut Context<Desk>) {
    s.left = false;
    s.right = false;
    assert!(s.workspace.live);
    s.open("Still.md".into(), w, cx);
    s.split_group(false, w, cx);
    s.action(Cmd::OtherRead, w, cx);
    s.edit_note("Media.md".into(), w, cx);
    s.split_group(false, w, cx);
    s.edit_note("Hidden.md".into(), w, cx);
    s.action(Cmd::Open(file.into()), w, cx);
    assert_eq!(s.active_file_path().as_deref(), Some(file), "{}", s.status);
    assert_eq!(s.grid.branches[0].1.state.selected, "Media.md");
    assert!(s.split.as_ref().unwrap().state.reading);
}

fn draft_text(title: &str) -> String {
    format!("- [ ] {title}\n\n![[Fragment]]\n\n```query\nfile:Fragment Маячок\n```\n")
}
fn raw_draft(title: &str) -> String {
    format!("\u{feff}{}", draft_text(title).replace('\n', "\r\n"))
}
pub(super) fn reader_ready(step: usize, s: &Desk, cx: &gpui::App) -> bool {
    if step >= 171 {
        return match step {
            187 => s.popouts.len() == 1,
            194 => s.popouts.is_empty(),
            _ => true,
        };
    }
    if step >= 159 {
        return super::window_conflicts::ready(step, s);
    }
    if step >= 150 {
        return super::tear::ready(step, s);
    }
    if step >= 137 {
        return super::base_position::ready(step, s, cx);
    }
    if step >= 116 {
        return super::document_windows::ready(step, s, cx);
    }
    if step >= 107 {
        return super::base_windows::ready(step, s, cx);
    }
    if step >= 98 {
        return super::linked_conflicts::ready(step, s);
    }
    if matches!(step, 93..=97) {
        return query_views(s).into_iter().all(|b| {
            b.result(0)
                .is_some_and(|r| r.files == if step == 96 { 10 } else { 11 })
                && b.result(1).is_some()
        }) && (step != 93 || super::TREE_POINTS.with_borrow(|p| p.contains_key(&188510)));
    }
    if matches!(step, 88..=90 | 92) {
        let label = match step {
            88 => "Начальная",
            89 => "Черновая",
            90 => "Последняя",
            _ => "Внешняя",
        };
        let live = &s.grid.branches[0].1.live;
        return s
            .split
            .as_ref()
            .unwrap()
            .page
            .iter()
            .any(|l| l.task.is_some() && l.text.contains(label))
            && live.card_text_contains(label)
            && live.1.cards.first_task().is_some();
    }
    if matches!(step, 84 | 86) {
        let media = &s.grid.branches[0].1.live.1;
        return s.pictures.dimensions("cover.svg").is_some()
            && s.pictures.dimensions("read.svg").is_some()
            && !media.pictures.areas.borrow().is_empty()
            && media.cards.first_task().is_some();
    }
    if !matches!(step, 78 | 80) {
        return true;
    }
    let p = &s.grid.branches[0].1;
    p.embeds.blocks.result(0).is_some()
        && (step == 78
            || p.page
                .iter()
                .any(|l| l.depth > 0 && l.text.contains("Маячок два")))
}

const READER: &str = "# Заголовок\n[[Pair]]\n\n> [!note]+ Раздел\n> Содержимое\n";
fn fold(rows: &[vault::ReadingLine]) -> Option<bool> {
    rows.iter().find_map(|l| l.callout.as_ref()?.fold)
}
fn click_tool(id: usize, w: &mut Window) {
    let button = super::TREE_POINTS.with_borrow(|p| p[&id]);
    w.on_next_frame(move |w, cx| super::live_click(button, false, w, cx));
}
fn click_reader(s: &Desk, i: usize, w: &mut Window) {
    let scroll = &s.grid.branches[0].1.scroll;
    let b = scroll.bounds_for_item(i).unwrap();
    // Focus the pane on the free end of the heading, outside its fold control.
    let x = if s.grid.branches[0].1.page[i].heading {
        b.right() - px(36.)
    } else {
        b.left() + px(17.)
    };
    let at = if s.grid.branches[0].1.page[i].task.is_some() {
        super::TREE_POINTS.with_borrow(|p| p[&188298])
    } else {
        point(x, b.center().y) + scroll.offset()
    };
    assert!(
        scroll.bounds().contains(&at),
        "{at:?} {:?}",
        scroll.bounds()
    );
    w.on_next_frame(move |w, cx| super::live_click(at, false, w, cx));
}
pub(super) fn grid_drag(
    s: &Desk,
    from: (usize, usize),
    to: (usize, usize),
    after: bool,
    w: &mut Window,
) {
    let locate = |(id, index): (usize, usize)| {
        let (scroll, item) = if id >= 2 {
            (&s.grid.branches[id - 2].1.branch_strip.scroll, index)
        } else {
            let other = (id == 1) != s.split.as_ref().unwrap().state.second_active;
            let row = s.pane_row(s.strip_tabs(other).len(), other);
            let item = row
                .order
                .iter()
                .enumerate()
                .filter(|&(_, &n)| row.document(n) || row.file(n).is_some())
                .nth(index)
                .unwrap()
                .0;
            (&s.strips[id].scroll, item)
        };
        let center = scroll.bounds_for_item(item).unwrap().center() + scroll.offset();
        assert!(
            scroll.bounds().contains(&center),
            "id {id} index {index} point {center:?}"
        );
        center
    };
    let end = locate(to) + point(px(if after { 6. } else { -6. }), px(0.));
    empty_groups::drag(locate(from), end, w);
}

fn shared_note(dir: &Path, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    s.apply_layout(Default::default(), w, cx);
    fs::write(dir.join("Pair.md"), "Другой документ").unwrap();
    s.v = vault::Vault::open(dir).unwrap().into();
    s.open("A.md".into(), w, cx);
    let editor = s.tabs[s.active].e.clone();
    editor.update(cx, |e, cx| {
        e.set_selected_range_with_direction(1..3, true, cx)
    });
    s.split_group(false, w, cx);
    s.open("Pair.md".into(), w, cx);
    s.switch_group(None, w, cx);
    assert_eq!(s.split.as_ref().unwrap().state.selected, "Pair.md");
    assert_eq!(s.tabs[s.active].e, editor);
    editor.update(cx, |e, cx| {
        e.set_value("Я Text", w, cx);
        e.set_selected_range(0..2, cx)
    });
    let hidden = |state: &vault::Split| {
        state
            .other
            .iter()
            .find(|v| v.path == "A.md")
            .unwrap()
            .selections
            .clone()
    };
    assert_eq!(hidden(&s.capture_split(cx).unwrap()), vec![(4, 6, true)]);
    assert_eq!(fs::read(dir.join("A.md")).unwrap(), b"Text");
    assert!(s.save_session(w, cx));
    let saved = s.v.layouts().unwrap().last.unwrap();
    let other = saved.split.as_ref().unwrap();
    assert_eq!(hidden(other), vec![(4, 6, true)]);
    assert_eq!(
        other
            .other
            .iter()
            .find(|v| v.path == "A.md")
            .unwrap()
            .revision,
        s.tabs[s.active].n.rev
    );
    s.apply_layout(saved, w, cx);
    s.switch_group(Some("A.md".into()), w, cx);
    let restored = s.tabs[s.active].e.clone();
    assert_eq!(restored.read(cx).selections()[0], (4..6, true));
    assert_eq!(restored.read(cx).selected_value().as_ref(), "ex");
    s.switch_group(None, w, cx);
    assert_eq!(restored.read(cx).selections()[0].0, 0..2);
    assert_eq!(s.tabs.iter().filter(|t| t.n.path == "A.md").count(), 1);
    restored.update(cx, |e, cx| e.set_value("Text", w, cx));
    assert!(s.sync(w, cx));
    assert_eq!(fs::read(dir.join("A.md")).unwrap(), b"Text");
    eprintln!(
        "Shared note hidden selection, UTF-8 shift, save, restore and independent active selection OK"
    );
}

fn cross(s: &Desk, side: usize, index: usize, w: &mut Window) {
    let source = &s.strips[side].scroll;
    let target = &s.strips[1 - side].scroll;
    let from = source.bounds_for_item(index).unwrap().center() + source.offset();
    let note = target.bounds_for_item(0).unwrap();
    let to = point(note.left() + px(6.), note.center().y) + target.offset();
    assert!(
        source.bounds().contains(&from) && target.bounds().contains(&to),
        "{from:?} {to:?}"
    );
    empty_groups::drag(from, to, w);
}

pub(super) fn check_window(s: &Desk, path: &str, w: &Window, cx: &mut Context<Desk>) {
    let link = &s.files_out[path];
    let child = link.view.read(cx);
    assert_eq!(child.active_file_path().as_deref(), Some(path));
    assert!(child.tabs.is_empty());
    use super::super::placement::monitor;
    let display = monitor(w).unwrap();
    assert_eq!(Some(display), w.display(cx).map(|d| d.id()));
    link.window
        .update(cx, |_, win, cx| {
            let actual = monitor(win).unwrap();
            assert_eq!(
                actual,
                display,
                "{path} {:?} GPUI {:?}",
                win.window_bounds().get_bounds(),
                win.display(cx).map(|d| d.id())
            );
            if win.display(cx).map(|d| d.id()) != Some(actual) {
                eprintln!("Delayed GPUI display update for {path}, Windows confirmed {actual:?}");
            }
            assert_ne!(display, cx.primary_display().unwrap().id());
        })
        .unwrap();
}
