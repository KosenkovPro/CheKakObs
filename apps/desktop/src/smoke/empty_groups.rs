use super::{Cmd, Desk, TREE_POINTS, live_click};
use gpui::{
    Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Window,
    point, px,
};

pub(super) fn advance(step: &mut usize, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    assert_eq!(s.tabs[s.active].n.path, "Лоцман.md");
    match *step {
        0 => {
            assert!(s.split.is_none() && s.empty_tabs.is_empty());
            TREE_POINTS.with_borrow_mut(|p| {
                for i in [80201, 80202, 90997] {
                    p.remove(&i);
                }
            });
            s.action(Cmd::Split(true), w, cx);
        }
        1 => {
            let Some(pos) = TREE_POINTS.with_borrow(|p| p.get(&90997).copied()) else {
                return;
            };
            w.on_next_frame(move |w, cx| live_click(pos, false, w, cx));
        }
        2 | 3 => {
            let other = *step == 3;
            let split = &s.split.as_ref().unwrap().state;
            assert!(split.second_active);
            assert_eq!(split.empty_tabs.contains(&true), other);
            assert_eq!(s.empty_index().is_none(), other);
            let Some(from) =
                TREE_POINTS.with_borrow(|p| p.get(&if other { 80202 } else { 80201 }).copied())
            else {
                return;
            };
            let to = s.strips[other as usize].scroll.bounds().center();
            assert!(
                s.strips[(!other) as usize].scroll.bounds().contains(&from),
                "{from:?}"
            );
            drag(from, to, w);
        }
        4 => {
            assert_eq!(s.empty_tabs, [true]);
            assert!(s.split.as_ref().unwrap().state.empty_tabs.is_empty());
            s.action(Cmd::SwitchGroup, w, cx);
            assert!(s.empty_tabs.is_empty());
            assert_eq!(s.capture_split(cx).unwrap().empty_tabs, [true]);
            s.action(Cmd::NewTab, w, cx);
        }
        5 => {
            assert_eq!(s.empty_tabs, [true]);
            assert_eq!(s.capture_split(cx).unwrap().empty_tabs, [true]);
            s.action(Cmd::CloseOtherTab, w, cx);
            assert!(s.capture_split(cx).unwrap().empty_tabs.is_empty());
            assert_eq!(s.empty_tabs, [true]);
            s.action(Cmd::NewOtherTab, w, cx);
            s.action(Cmd::MergeGroups, w, cx);
            assert!(s.split.is_none());
            assert_eq!(s.empty_tabs, [true, false]);
            s.action(Cmd::Close, w, cx);
            assert_eq!(s.empty_tabs.len(), 1);
            // After merging, a note may be the nearest visual neighbour.
            s.action(Cmd::SelectEmpty(0), w, cx);
            s.action(Cmd::Close, w, cx);
            assert!(s.tabs.iter().any(|t| t.n.path == "Лоцман.md"));
            s.edit_note("Лоцман.md".into(), w, cx);
            // Give the drag source and destination room on narrow monitors.
            assert!(s.left && s.right);
            s.action(Cmd::ToggleLeft, w, cx);
            s.action(Cmd::ToggleRight, w, cx);
            assert!(s.empty_tabs.is_empty());
            assert_eq!(s.tabs[s.active].n.path, "Лоцман.md");
            eprintln!("Empty groups plus, two real drops, switch, close and merge OK");
            s.move_tab(s.active, false, false, None, w, cx);
            TREE_POINTS.with_borrow_mut(|p| {
                p.remove(&80201);
                p.remove(&80203);
            });
            s.action(Cmd::NewTab, w, cx);
        }
        6 => {
            let Some((from, to)) =
                TREE_POINTS.with_borrow(|p| Some((*p.get(&80201)?, *p.get(&80203)?)))
            else {
                return;
            };
            let bounds = s.strips[0].scroll.bounds();
            assert!(
                bounds.contains(&from) && bounds.contains(&to),
                "{bounds:?} {from:?} {to:?}"
            );
            assert!(from.x > to.x);
            drag(from, to, w);
        }
        7 => {
            let last = s.tabs.len() - 1;
            assert!(last > 0);
            assert_eq!(s.empty_slots.before(last), 0..1);
            let (blank, note) = TREE_POINTS.with_borrow(|p| (p[&80201], p[&80203]));
            assert!(blank.x < note.x, "{blank:?} {note:?}");
            s.action(Cmd::Cycle(true), w, cx);
            assert!(s.empty_index().is_none());
            assert_eq!(s.tabs[s.active].n.path, "Лоцман.md");
            s.action(Cmd::Cycle(false), w, cx);
            assert_eq!(s.empty_index(), Some(0));
            TREE_POINTS.with_borrow_mut(|p| {
                for i in [80204, 80205, 80206] {
                    p.remove(&i);
                }
            });
            s.action(Cmd::Stack, w, cx);
            assert!(s.is_stack(false));
        }
        8 => {
            let Some((blank, note)) =
                TREE_POINTS.with_borrow(|p| Some((*p.get(&80204)?, *p.get(&80206)?)))
            else {
                return;
            };
            assert!(note.x - blank.x > px(150.), "empty body {blank:?} {note:?}");
            w.on_next_frame(move |w, cx| live_click(note, false, w, cx));
        }
        9 => {
            assert!(s.is_stack(false) && s.empty_index().is_none());
            let (blank, note) = TREE_POINTS.with_borrow(|p| (p[&80204], p[&80206]));
            assert_eq!(note.x - blank.x, px(32.));
            w.on_next_frame(move |w, cx| live_click(blank, false, w, cx));
        }
        10 => {
            assert_eq!(s.empty_index(), Some(0));
            assert!(s.is_stack(false));
            s.action(Cmd::Cycle(true), w, cx);
            assert!(s.empty_index().is_none() && s.is_stack(false));
            s.action(Cmd::Cycle(false), w, cx);
            assert_eq!(s.empty_index(), Some(0));
            s.action(Cmd::Split(true), w, cx);
            s.action(Cmd::SwitchGroup, w, cx);
            assert!(s.is_stack(true) && !s.is_stack(false));
        }
        11 => {
            let Some(blank) = TREE_POINTS.with_borrow(|p| p.get(&80205).copied()) else {
                return;
            };
            w.on_next_frame(move |w, cx| live_click(blank, false, w, cx));
        }
        12 => {
            assert!(s.is_stack(false) && !s.is_stack(true));
            assert_eq!(s.empty_index(), Some(0));
            assert!(s.split.as_ref().unwrap().state.other.is_empty());
            s.action(Cmd::MergeGroups, w, cx);
            assert_eq!(s.empty_tabs, [true, false]);
            s.action(Cmd::SelectEmpty(1), w, cx);
            s.action(Cmd::Close, w, cx);
            assert_eq!(s.empty_tabs.len(), 1);
            s.action(Cmd::SelectEmpty(0), w, cx);
            assert_eq!(s.empty_tabs, [true]);
            s.action(Cmd::Stack, w, cx);
            assert!(!s.is_stack(false));
            let last = s.tabs.len() - 1;
            assert_eq!(s.empty_slots.before(last), 0..1);
            eprintln!("Stacked blank spine, note, cycle, mirror click and unstack OK");
            s.action(Cmd::Open("Без связей.md".into()), w, cx);
            assert_eq!(s.active, last);
            assert_eq!(s.tabs[last].n.path, "Без связей.md");
            assert_eq!(s.tabs[last + 1].n.path, "Лоцман.md");
            assert!(s.empty_tabs.is_empty());
            s.action(Cmd::Close, w, cx);
            assert_eq!(s.tabs[s.active].n.path, "Лоцман.md");
            s.action(Cmd::ToggleLeft, w, cx);
            s.action(Cmd::ToggleRight, w, cx);
            eprintln!("Empty tab insertion, visible order, cycle and replacement OK");
        }
        _ => unreachable!(),
    }
    *step += 1;
    cx.notify();
}

pub(super) fn pathless(s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    let before = s.v.read("Обзор.md").unwrap();
    s.check_mcp_commands("new-tab", w, cx);
    s.check_mcp_commands("split-right", w, cx);
    assert!(s.tabs.is_empty());
    assert_eq!(s.empty_tabs, [true]);
    let other = s.capture_split(cx).unwrap();
    assert!(other.current.is_empty() && other.other.is_empty() && other.selected.is_empty());
    assert_eq!(other.empty_tabs, [true]);
    s.action(Cmd::SwitchGroup, w, cx);
    assert!(s.capture_split(cx).unwrap().second_active);
    s.action(Cmd::NewTab, w, cx);
    s.action(Cmd::RotateGroups, w, cx);
    let groups = s
        .mcp_groups("desktop_groups", &serde_json::json!({}), w, cx)
        .unwrap();
    assert_eq!(groups["active"], 2);
    s.action(Cmd::ToggleGroupZoom, w, cx);
    assert!(s.group_zoomed());
    assert!(!s.enabled(&Cmd::BalanceGroups));
    let restore =
        |token: &serde_json::Value| serde_json::json!({"operation":"restore","token":token});
    assert!(
        s.mcp_groups("desktop_group_control", &restore(&groups["token"]), w, cx)
            .is_err()
    );
    let zoom = s
        .mcp_groups("desktop_groups", &serde_json::json!({}), w, cx)
        .unwrap();
    assert_eq!(zoom["maximized"], true);
    assert_eq!(zoom["dividersVisible"], false);
    let mut hidden = groups["dividers"].clone();
    assert_eq!(hidden.as_array().unwrap().len(), 1);
    assert_eq!(hidden[0]["menu"].as_array().unwrap().len(), 3);
    hidden[0]["menu"] = serde_json::json!([]);
    assert_eq!(zoom["dividers"], hidden);
    assert_eq!(zoom["titles"].as_array().unwrap().len(), 2);
    assert_eq!(s.maximized_slot(), Some(1));
    let focus = serde_json::json!({"operation":"focus","group":1,"token":zoom["token"]});
    s.mcp_groups("desktop_group_control", &focus, w, cx)
        .unwrap();
    assert_eq!(s.maximized_slot(), Some(0));
    assert!(
        s.mcp_groups("desktop_group_control", &restore(&zoom["token"]), w, cx)
            .is_err()
    );
    s.action(Cmd::NextGroup, w, cx);
    assert_eq!(s.maximized_slot(), Some(1));
    let back = s
        .mcp_groups("desktop_groups", &serde_json::json!({}), w, cx)
        .unwrap();
    s.mcp_groups("desktop_group_control", &restore(&back["token"]), w, cx)
        .unwrap();
    assert!(!s.group_zoomed());
    let restored = s
        .mcp_groups("desktop_groups", &serde_json::json!({}), w, cx)
        .unwrap();
    assert_eq!(restored["dividers"], groups["dividers"]);
    assert!(s.save_session(w, cx), "{}", s.status);
    let saved = s.v.layouts().unwrap().last.unwrap();
    assert!(saved.tabs.is_empty());
    s.apply_layout(saved, w, cx);
    assert_eq!(s.empty_tabs, [false, true]);
    let split = s.capture_split(cx).unwrap();
    assert!(split.down && split.second_active && split.other.is_empty());
    s.action(Cmd::Close, w, cx);
    s.action(Cmd::Open("Обзор.md".into()), w, cx);
    assert!(s.empty_tabs.is_empty());
    assert_eq!(s.group_tabs().len(), 1);
    s.action(Cmd::SwitchGroup, w, cx);
    assert!(s.group_tabs().is_empty());
    assert_eq!(s.empty_tabs, [true]);
    assert!(s.save_session(w, cx), "{}", s.status);
    s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
    assert!(s.group_tabs().is_empty());
    s.action(Cmd::Open("Обзор.md".into()), w, cx);
    assert!(s.empty_tabs.is_empty());
    assert_eq!(s.tabs.len(), 1);
    assert_eq!(s.group_tabs().len(), 1);
    s.action(Cmd::NewTab, w, cx);
    s.action(Cmd::Cycle(false), w, cx);
    s.action(Cmd::Close, w, cx);
    assert!(s.group_tabs().is_empty());
    assert_eq!(s.empty_tabs, [true]);
    assert_eq!(s.tabs.len(), 1);
    s.action(Cmd::CloseOtherTab, w, cx);
    assert!(s.split.is_none() && s.tabs.is_empty());
    assert_eq!(s.empty_tabs, [true]);
    s.action(Cmd::Split(false), w, cx);
    s.action(Cmd::Close, w, cx);
    assert!(s.split.is_none() && s.tabs.is_empty());
    assert_eq!(s.empty_tabs, [true]);
    s.action(Cmd::Split(false), w, cx);
    s.action(Cmd::CloseOtherTab, w, cx);
    assert!(s.split.is_none());
    s.action(Cmd::Close, w, cx);
    assert!(s.empty_tabs.is_empty() && s.tabs.is_empty());
    assert_eq!(before.rev, s.v.read("Обзор.md").unwrap().rev);
    eprintln!("Pathless split, switch, restore, shared file, last note and blank close OK");
}

pub(super) fn drag(from: gpui::Point<gpui::Pixels>, to: gpui::Point<gpui::Pixels>, w: &mut Window) {
    drag_then(from, to, w, move |w| release(to, w));
}
pub(super) fn drag_then(
    from: gpui::Point<gpui::Pixels>,
    to: gpui::Point<gpui::Pixels>,
    w: &mut Window,
    after: impl FnOnce(&mut Window) + 'static,
) {
    let button = MouseButton::Left;
    w.on_next_frame(move |w, cx| {
        w.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position: from,
                pressed_button: None,
                modifiers: Default::default(),
            }),
            cx,
        );
        w.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button,
                position: from,
                click_count: 1,
                modifiers: Default::default(),
                first_mouse: false,
            }),
            cx,
        );
        for position in [from + point(px(12.), px(0.)), to] {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: Some(button),
                    modifiers: Default::default(),
                }),
                cx,
            );
        }
        assert!(cx.has_active_drag());
        after(w);
    });
}
pub(super) fn release(to: gpui::Point<gpui::Pixels>, w: &mut Window) {
    let button = MouseButton::Left;
    w.on_next_frame(move |w, cx| {
        w.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button,
                position: to,
                click_count: 1,
                modifiers: Default::default(),
            }),
            cx,
        );
    });
}
