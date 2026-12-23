use super::{Desk, Window, empty_groups};
use gpui::{Context, ScrollHandle, point, px};
pub(super) fn setup(s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    s.apply_layout(Default::default(), w, cx);
    s.left = false;
    s.right = false;
    s.edit_note("R000.md".into(), w, cx);
    s.edit_note("R001.md".into(), w, cx);
}
fn drag(row: &ScrollHandle, i: usize, w: &mut Window) {
    let from = row.bounds_for_item(i).unwrap().center() + row.offset();
    assert!(row.bounds().contains(&from));
    empty_groups::drag(from, point(px(-40.), px(180.)), w);
}
pub(super) fn pull(s: &Desk, key: usize, w: &mut Window) {
    let row = s.file_row(s.group_tabs().len());
    let i = row.order.iter().position(|&n| n == key).unwrap();
    drag(&s.strips[0].scroll, i, w);
}
pub(super) fn ready(step: usize, s: &Desk) -> bool {
    if matches!(step, 151 | 154 | 157) {
        s.popouts.len() == 1
    } else {
        s.popouts.is_empty()
    }
}
pub(super) fn advance(step: usize, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) -> bool {
    eprintln!("Tab tear {step}");
    match step {
        150 => {
            assert_eq!(s.group_tabs()[0].n.path, "R000.md");
            pull(s, 0, w);
        }
        151 | 154 | 157 => {
            let h = s.popouts[0];
            let display = crate::placement::monitor(w).unwrap();
            if step == 154 {
                assert_eq!(s.window_blanks[&h.window_id()], [true]);
                assert!(s.empty_tabs.is_empty());
            } else {
                let tab = s.window_tab(h).unwrap();
                let expected = if step == 151 { "R000.md" } else { "R001.md" };
                assert_eq!(tab.n.path, expected);
                assert_eq!(s.tabs.iter().filter(|t| t.n.path == expected).count(), 1);
            }
            h.update(cx, |_, other, _| {
                assert_eq!(crate::placement::monitor(other), Some(display));
                other.on_next_frame(|w, cx| super::scripted_key("ctrl-shift-w", w, cx));
            })
            .unwrap();
        }
        152 => {
            assert!(s.tabs.iter().all(|t| t.popout.is_none()));
            s.show_empty(None, w, cx);
        }
        153 => {
            pull(s, s.file_row(s.group_tabs().len()).blank_start(), w);
        }
        155 => {
            s.edit_note("R001.md".into(), w, cx);
            s.split_group(false, w, cx);
            s.split_group(true, w, cx);
        }
        156 => {
            assert_eq!(s.grid_labels(2), ["R001.md"]);
            drag(&s.grid.branches[0].1.branch_strip.scroll, 0, w);
        }
        158 => {
            assert!(s.tabs.iter().all(|t| t.popout.is_none()));
            eprintln!("Tab tear Base, note, blank and branch OK");
            return true;
        }
        _ => unreachable!(),
    }
    false
}
