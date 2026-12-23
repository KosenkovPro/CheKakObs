use super::{Cmd, Desk, Window, empty_groups, file_tabs};
use crate::{PaneTarget, pane_file::Preview};
use gpui::{App, Context, point, px};
use std::{fs, path::Path};

const PATH: &str = "Pair.base";
const BODY: &str = "views:\n  - type: table\n    name: First\n  - type: table\n    name: Second\n";

pub(super) fn setup(s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    s.apply_layout(Default::default(), w, cx);
    s.left = false;
    s.right = false;
    s.edit_note("A.md".into(), w, cx);
    s.split_group(false, w, cx);
    s.split_group(true, w, cx);
    s.split_group(true, w, cx);
    s.action(Cmd::Open(PATH.into()), w, cx);
    assert_eq!(s.grid_file_owner(PATH), Some(0));
    s.action(Cmd::Popout, w, cx);
}

pub(super) fn ready(step: usize, s: &Desk, cx: &App) -> bool {
    let loaded = |view: &crate::bases::View| {
        view.data
            .as_ref()
            .is_some_and(|r| r.as_ref().is_ok_and(|doc| doc.table.is_ok()))
    };
    let parked =
        || matches!(s.grid.branches[0].1.file.as_ref(),Some(Preview::Base(v)) if loaded(v));
    let child = || {
        s.files_out
            .get(PATH)
            .and_then(|l| l.view.read(cx).base.as_ref())
            .is_some_and(loaded)
    };
    match step {
        107 | 108 | 112 | 113 => child(),
        109 | 110 => child() && parked(),
        111 => s.files_out.is_empty() && parked(),
        114 | 115 => s.files_out.is_empty() && s.base.as_ref().is_some_and(loaded),
        _ => false,
    }
}
fn park(s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    s.action(Cmd::SwitchGroup, w, cx);
    let id = s.grid.branches[0].1.mirror.entity_id();
    assert!(PaneTarget::Branch(id).focus(s, w, cx));
    assert_eq!(s.grid_file_owner(PATH), Some(2));
    assert_eq!(s.grid_labels(2), ["A.md", PATH]);
}
fn select(s: &Desk, i: usize, cx: &mut Context<Desk>) {
    let link = &s.files_out[PATH];
    let row = &link.view.read(cx).base.as_ref().unwrap().choices;
    let at = row.bounds_for_item(i).unwrap().center() + row.offset();
    assert!(row.bounds().contains(&at));
    link.window
        .update(cx, |_, other, _| {
            other.on_next_frame(move |w, cx| super::live_click(at, false, w, cx))
        })
        .unwrap();
}
fn verify_parked(s: &Desk, i: usize) {
    let p = &s.grid.branches[0].1;
    assert!(matches!(p.state.shared_view(PATH),Some(vault::FileView::Base(v)) if v.view==i));
    assert!(matches!(&p.file,Some(Preview::Base(v)) if v.index==i));
}
pub(super) fn advance(
    step: usize,
    dir: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    match step {
        107 => {
            file_tabs::check_window(s, PATH, w, cx);
            select(s, 1, cx);
        }
        108 => {
            assert_eq!(
                s.files_out[PATH].view.read(cx).base.as_ref().unwrap().index,
                1
            );
            park(s, w, cx);
        }
        109 => {
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert!(saved.file_windows.contains_key(PATH));
            assert!(
                matches!(saved.grid.as_ref().unwrap().branches[0].1.shared_view(PATH),Some(vault::FileView::Base(v)) if v.view==1)
            );
            s.apply_layout(saved, w, cx);
        }
        110 => {
            verify_parked(s, 1);
            file_tabs::check_window(s, PATH, w, cx);
            let link = &s.files_out[PATH];
            assert_eq!(link.view.read(cx).base.as_ref().unwrap().index, 1);
            link.window
                .update(cx, |_, other, cx| {
                    link.view.update(cx, |child, cx| {
                        child.show_base(PATH.into(), Some(0), other, cx);
                        child.action(Cmd::Popout, other, cx);
                    })
                })
                .unwrap();
        }
        111 => {
            verify_parked(s, 0);
            let id = s.grid.branches[0].1.mirror.entity_id();
            assert!(PaneTarget::Branch(id).focus(s, w, cx));
            assert_eq!(s.base.as_ref().unwrap().index, 0);
            s.action(Cmd::Popout, w, cx);
        }
        112 => {
            file_tabs::check_window(s, PATH, w, cx);
            select(s, 1, cx);
        }
        113 => {
            let link = &s.files_out[PATH];
            assert_eq!(link.view.read(cx).base.as_ref().unwrap().index, 1);
            let row = &s.grid.branches[1].1.branch_strip.scroll;
            let at =
                row.bounds_for_item(0).unwrap().center() + row.offset() - point(px(6.), px(0.));
            assert!(row.bounds().contains(&at));
            let target = w.bounds().origin + at;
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
        114 => {
            let owner = s.grid_file_owner(PATH).unwrap();
            assert_eq!(s.grid_labels(owner), [PATH, "A.md"]);
            assert_eq!(s.base.as_ref().unwrap().index, 1);
            assert_eq!(s.grid_labels(2), ["A.md"]);
            file_tabs::grid_drag(s, (owner, 0), (2, 0), true, w);
        }
        115 => {
            let owner = s.grid_file_owner(PATH).unwrap();
            assert_eq!(s.grid_labels(owner), ["A.md", PATH]);
            assert_eq!(s.base.as_ref().unwrap().index, 1);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            let saved = s.v.layouts().unwrap().last.unwrap();
            assert!(saved.file_windows.is_empty());
            s.apply_layout(saved, w, cx);
            assert_eq!(s.grid_file_owner(PATH), Some(owner));
            assert_eq!(s.base.as_ref().unwrap().index, 1);
            assert_eq!(fs::read(dir.join(PATH)).unwrap(), BODY.as_bytes());
            assert_eq!(fs::read(dir.join("A.md")).unwrap(), b"Text");
            eprintln!(
                "Grid Base four groups, child switch, inactive load, window restore, close, return drag, reorder and bytes OK"
            );
            return true;
        }
        _ => unreachable!(),
    }
    false
}
