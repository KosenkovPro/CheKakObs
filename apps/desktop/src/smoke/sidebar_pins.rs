use super::empty_groups::{drag, drag_then, release};
use super::{Cmd, Desk, TREE_POINTS, Window};
use gpui::{
    Context, Focusable, MouseButton, MouseMoveEvent, Pixels, PlatformInput, Point, point, px,
};
use std::{fs, path::Path, sync::Arc};
use vault::RightTab::{Outgoing, Outline, Properties};

const ROOT: &str = "Панели";
const A: &str = "А.md";
const B: &str = "Б.md";
const C: &str = "В.md";
const MOVED: &str = "Раздел.md";

fn raw(name: &str) -> String {
    format!("\u{feff}---\r\nkey: \"исходное\" # сохранить\r\n---\r\n# {name}\r\n# Конец\r\n")
}
fn click(id: usize, w: &mut Window) {
    let at = TREE_POINTS.with_borrow(|p| p[&id]);
    w.on_next_frame(move |w, cx| super::live_click(at, false, w, cx));
}
fn heading(index: usize) -> Point<Pixels> {
    TREE_POINTS.with_borrow(|p| p[&(188601 + index)])
}
fn long_note(moved: bool) -> String {
    let mut raw = String::from("\u{feff}---\r\nkey: \"тест\" # сохранить\r\n---\r\n");
    for i in 0..150 {
        let n = if moved { (i + 1) % 150 } else { i };
        match n {
            0 => raw.push_str("# Раздел 0\r\n## Ветка\r\n### Глубже\r\nтекст\r\n"),
            75 => raw.push_str("# Раздел 0\r\n## Другая ветка\r\n"),
            _ => raw.push_str(&format!("# Раздел {n}\r\n")),
        }
    }
    raw
}
fn edge(s: &Desk, up: bool) -> Point<Pixels> {
    let bounds = s.tabs[s.panel_index(Outline).unwrap()]
        .outline
        .scroll
        .bounds();
    point(
        bounds.center().x,
        if up {
            bounds.top() + px(4.)
        } else {
            bounds.bottom() - px(4.)
        },
    )
}
pub(super) fn scrolled(s: &Desk, w: &mut Window, cx: &gpui::App, up: bool) -> bool {
    let tab = &s.tabs[s.panel_index(Outline).unwrap()];
    assert!(cx.has_active_drag() && crate::outline::dragging(tab.e.entity_id(), w, cx));
    let scroll = &tab.outline.scroll;
    if TREE_POINTS.with_borrow(|p| {
        p.get(&if up { 188601 } else { 188751 })
            .is_some_and(|at| scroll.bounds().contains(at))
    }) && (if up {
        -scroll.offset().y
    } else {
        scroll.max_offset().y + scroll.offset().y
    }) <= px(1.)
    {
        eprintln!("Outline edge reached at {:?}", scroll.offset());
        return true;
    }
    let position = edge(s, up);
    w.on_next_frame(move |w, cx| {
        w.dispatch_event(
            PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                modifiers: Default::default(),
            }),
            cx,
        );
    });
    false
}
pub(super) fn setup(dir: &Path, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    s.apply_layout(Default::default(), w, cx);
    let root = dir.join(ROOT);
    fs::create_dir(&root).unwrap();
    for path in [A, B, C] {
        fs::write(root.join(path), raw(path)).unwrap();
    }
    s.v = vault::Vault::open(&root).unwrap().into();
    s.workspace = s.v.workspace().unwrap();
    s.layouts = s.v.layouts().unwrap();
    s.recent_documents.clear();
    s.left = false;
    s.edit_note(A.into(), w, cx);
    s.action(Cmd::Outline, w, cx);
}
fn single_view(s: &Desk, path: &str) {
    let split = &s.split.as_ref().unwrap().state;
    let count = split.current.iter().filter(|p| **p == path).count()
        + split.other.iter().filter(|v| v.path == path).count()
        + s.grid
            .branches
            .iter()
            .flat_map(|(_, p)| &p.state.other)
            .filter(|v| v.path == path)
            .count();
    assert_eq!(count, 1, "duplicate panel target {path}");
    assert_eq!(s.tabs.iter().filter(|t| t.n.path == path).count(), 1);
}
fn check_focus(s: &Desk, path: &str, w: &Window, cx: &mut Context<Desk>) {
    let h = s.popouts[0];
    let tab = s.window_tab(h).unwrap();
    assert_eq!(tab.n.path, path);
    h.update(cx, |_, other, cx| {
        assert_eq!(
            crate::placement::monitor(other),
            crate::placement::monitor(w)
        );
        assert!(tab.e.read(cx).focus_handle(cx).is_focused(other));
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
    eprintln!("Sidebar pins step {step}");
    match step {
        171 => {
            assert_eq!(s.right_tab(), Outline);
            click(19, w);
        }
        172 => {
            assert_eq!(s.panel_path(Outline).as_deref(), Some(A));
            s.edit_note(B.into(), w, cx);
            s.action(Cmd::Properties, w, cx);
        }
        173 => click(19, w),
        174 => {
            assert_eq!(s.panel_path(Properties).as_deref(), Some(B));
            s.action(Cmd::PinLinks, w, cx);
            s.edit_note(C.into(), w, cx);
            s.action(Cmd::Outgoing, w, cx);
            s.action(Cmd::PinPanel(Outgoing), w, cx);
            s.action(Cmd::Properties, w, cx);
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
        }
        175 => {
            assert_eq!(s.tabs[s.active].n.path, C);
            assert_eq!(s.panel_path(Properties).as_deref(), Some(B));
            assert_eq!(s.panel_path(Outline).as_deref(), Some(A));
            assert_eq!(s.pinned_path().as_deref(), Some(B));
            assert_eq!(s.panel_path(Outgoing).as_deref(), Some(C));
            click(188600, w);
        }
        176 => {
            assert_eq!(s.tabs[s.active].n.path, B);
            s.picker
                .as_ref()
                .unwrap()
                .input
                .update(cx, |q, cx| q.set_value("новое", w, cx));
            s.apply_property(w, cx);
            assert!(s.picker.is_none(), "{}", s.status);
            assert_eq!(
                fs::read(root.join(B)).unwrap(),
                raw(B).replace("исходное", "новое").as_bytes()
            );
            s.action(Cmd::NewTab, w, cx);
            s.action(Cmd::Outline, w, cx);
        }
        177 => {
            assert!(s.empty_index().is_some());
            click(188601, w);
        }
        178 => {
            assert!(s.empty_index().is_none());
            assert_eq!(s.tabs[s.active].n.path, A);
            let plan = s.v.plan_rename(A, MOVED).unwrap();
            Arc::make_mut(&mut s.v)
                .apply_rename(plan, vault::LinkPolicy::Once)
                .unwrap();
            s.moved(A, MOVED, w, cx);
            assert_eq!(s.panel_path(Outline).as_deref(), Some(MOVED));
            s.edit_note(C.into(), w, cx);
        }
        179 => {
            s.outline_enter(w, cx);
            assert_eq!(s.tabs[s.active].n.path, MOVED);
            s.action(Cmd::Close, w, cx);
        }
        180 => {
            assert!(s.panel_path(Outline).is_none());
            assert_eq!(s.pinned_path().as_deref(), Some(B));
            assert_eq!(s.panel_path(Outgoing).as_deref(), Some(C));
            assert_eq!(s.panel_path(Properties).as_deref(), Some(B));
            s.edit_note(C.into(), w, cx);
            s.action(Cmd::Properties, w, cx);
        }
        181 => click(19, w),
        182 => {
            assert!(s.panel_path(Properties).is_none());
            assert_eq!(s.panel_index(Properties), Some(s.active));
            assert_eq!(s.tabs[s.active].n.path, C);
            assert_eq!(fs::read(root.join(MOVED)).unwrap(), raw(A).as_bytes());
            assert_eq!(fs::read(root.join(C)).unwrap(), raw(C).as_bytes());
            eprintln!(
                "Sidebar pins restored, inactive YAML, empty tab, rename, close and unpin OK"
            );
            s.edit_note(B.into(), w, cx);
            s.action(Cmd::Outline, w, cx);
            s.action(Cmd::PinPanel(Outline), w, cx);
            s.edit_note(C.into(), w, cx);
            s.split_group(false, w, cx);
            s.switch_group(None, w, cx);
            single_view(s, B);
        }
        183 => {
            assert_eq!(s.group_tabs().len(), 1);
            click(188601, w);
        }
        184 => {
            single_view(s, B);
            let t = &s.tabs[s.active];
            assert_eq!(t.n.path, B);
            assert!(t.e.read(cx).focus_handle(cx).is_focused(w));
            assert_eq!(t.e.read(cx).cursor_position().line, 3);
            s.action(Cmd::Properties, w, cx);
            s.action(Cmd::PinPanel(Properties), w, cx);
            s.switch_group(Some(C.into()), w, cx);
            s.add_branch(true, w, cx);
            s.next_group(w, cx);
            assert!(s.grid.contains(B));
            single_view(s, B);
        }
        185 => click(188600, w),
        186 => {
            single_view(s, B);
            assert_eq!(s.tabs[s.active].n.path, B);
            assert!(
                s.picker
                    .as_ref()
                    .unwrap()
                    .input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(w)
            );
            s.dismiss_picker(w, cx);
            s.merge_groups(cx);
            s.action(Cmd::PinPanel(Properties), w, cx);
            s.edit_note(C.into(), w, cx);
            s.action(Cmd::PinPanel(Properties), w, cx);
            s.action(Cmd::Outline, w, cx);
            let ids = [C, B].map(|path| {
                s.tabs
                    .iter()
                    .find(|t| t.n.path == path)
                    .unwrap()
                    .e
                    .entity_id()
            });
            s.detach_group(ids.to_vec(), None, Default::default(), w, cx);
        }
        187 => {
            assert_eq!(s.window_tab(s.popouts[0]).unwrap().n.path, C);
            click(188601, w);
        }
        188 => {
            check_focus(s, B, w, cx);
            assert_eq!(s.tabs[s.active].e.read(cx).cursor_position().line, 3);
            drag(heading(0), heading(1), w);
        }
        189 => {
            check_focus(s, B, w, cx);
            let moved = raw(B)
                .replace("исходное", "новое")
                .replace("# Б.md\r\n# Конец", "# Конец\r\n# Б.md");
            assert_eq!(fs::read(root.join(B)).unwrap(), moved.as_bytes());
            for redo in [false, true, false] {
                s.action(Cmd::TaskHistory(redo), w, cx);
                let expected = if redo {
                    moved.clone()
                } else {
                    raw(B).replace("исходное", "новое")
                };
                assert_eq!(fs::read(root.join(B)).unwrap(), expected.as_bytes());
            }
            assert_eq!(
                fs::read(root.join(B)).unwrap(),
                raw(B).replace("исходное", "новое").as_bytes()
            );
            s.action(Cmd::Properties, w, cx);
        }
        190 => click(188600, w),
        191 => {
            assert_eq!(s.tabs[s.active].n.path, C);
            s.picker
                .as_ref()
                .unwrap()
                .input
                .update(cx, |q, cx| q.set_value("окно", w, cx));
            s.apply_property(w, cx);
            assert!(s.picker.is_none(), "{}", s.status);
        }
        192 => {
            check_focus(s, C, w, cx);
            assert_eq!(
                fs::read(root.join(C)).unwrap(),
                raw(C).replace("исходное", "окно").as_bytes()
            );
            s.action(Cmd::Outline, w, cx);
            s.outline_enter(w, cx);
        }
        193 => {
            check_focus(s, B, w, cx);
            s.popouts[0]
                .update(cx, |_, other, _| {
                    other.on_next_frame(|w, cx| super::scripted_key("ctrl-shift-w", w, cx))
                })
                .unwrap();
        }
        194 => {
            assert_eq!(s.panel_path(Outline).as_deref(), Some(B));
            assert_eq!(s.panel_path(Properties).as_deref(), Some(C));
            assert_eq!(
                fs::read(root.join(B)).unwrap(),
                raw(B).replace("исходное", "новое").as_bytes()
            );
            assert_eq!(
                fs::read(root.join(C)).unwrap(),
                raw(C).replace("исходное", "окно").as_bytes()
            );
            eprintln!("Sidebar groups and popout focus, section undo and YAML OK");
            s.edit_note(C.into(), w, cx);
        }
        195 | 199 => drag_then(heading(0), heading(1), w, |_| {}),
        196 => {
            assert!(cx.has_active_drag());
            s.action(Cmd::PinPanel(Outline), w, cx);
            assert_eq!(s.panel_index(Outline), Some(s.active));
        }
        197 | 201 => {
            assert!(cx.has_active_drag());
            release(heading(1), w);
        }
        198 => {
            assert!(!cx.has_active_drag());
            assert!(s.status.starts_with("Перенос отменён"), "{}", s.status);
            assert_eq!(s.tabs[s.active].n.path, C);
            assert_eq!(
                fs::read(root.join(C)).unwrap(),
                raw(C).replace("исходное", "окно").as_bytes()
            );
            assert_eq!(
                fs::read(root.join(B)).unwrap(),
                raw(B).replace("исходное", "новое").as_bytes()
            );
            s.edit_note(B.into(), w, cx);
            s.action(Cmd::PinPanel(Outline), w, cx);
            s.edit_note(C.into(), w, cx);
        }
        200 => {
            assert!(cx.has_active_drag());
            fs::write(root.join(B), raw("Извне")).unwrap();
            s.reload_after_move(&[], w, cx);
            s.status.clear();
        }
        202 => {
            assert!(s.status.starts_with("Перенос отменён"), "{}", s.status);
            assert_eq!(s.tabs[s.active].n.path, C);
            assert_eq!(fs::read(root.join(B)).unwrap(), raw("Извне").as_bytes());
            fs::write(root.join(B), raw(B).replace("# Конец", "## Конец")).unwrap();
            s.reload_after_move(&[], w, cx);
            s.status.clear();
        }
        203 => drag(heading(0), heading(1), w),
        204 => {
            assert!(s.status.starts_with("Перенос отменён"), "{}", s.status);
            assert_eq!(s.tabs[s.active].n.path, C);
            assert_eq!(
                fs::read(root.join(B)).unwrap(),
                raw(B).replace("# Конец", "## Конец").as_bytes()
            );
            fs::write(root.join(B), long_note(false)).unwrap();
            s.reload_after_move(&[], w, cx);
            TREE_POINTS.with_borrow_mut(|p| p.remove(&188751));
        }
        205 => click(188800, w),
        206 | 212 => {
            let up = step == 212;
            let tree = &s.tabs[s.panel_index(Outline).unwrap()].outline;
            tree.check_moved_fold(up);
            let from = heading(if up { 150 } else { 0 });
            assert!(
                tree.scroll.bounds().contains(&from),
                "source {from:?} outside {:?}",
                tree.scroll.bounds()
            );
            let to = edge(s, up);
            TREE_POINTS.with_borrow_mut(|p| p.remove(&if up { 188601 } else { 188751 }));
            drag_then(from, to, w, |_| {});
        }
        207 | 213 => {
            let to = heading(if step == 213 { 0 } else { 150 });
            w.on_next_frame(move |w, cx| {
                w.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: to,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Default::default(),
                    }),
                    cx,
                );
                release(to, w);
            });
        }
        209 | 211 => {
            assert!(s.sync(w, cx), "{}", s.status);
            assert_eq!(
                fs::read(root.join(B)).unwrap(),
                long_note(step == 211).as_bytes()
            );
        }
        208 | 210 | 214 => {
            let last = step == 208;
            assert!(!cx.has_active_drag());
            assert_eq!(s.tabs[s.active].n.path, B, "{}", s.status);
            let t = &s.tabs[s.active];
            t.outline.check_moved_fold(last);
            let at = heading(if last { 150 } else { 0 });
            let bounds = t.outline.scroll.bounds();
            assert!(
                bounds.contains(&at),
                "step {step} target {at:?} outside {bounds:?} offset {:?}",
                t.outline.scroll.offset()
            );
            assert_eq!(fs::read(root.join(B)).unwrap(), long_note(last).as_bytes());
            assert_eq!(
                fs::read(root.join(C)).unwrap(),
                raw(C).replace("исходное", "окно").as_bytes()
            );
            if step == 214 {
                eprintln!(
                    "Outline drag folded duplicate, 151 visible headings, keyboard undo, redo and reverse scroll OK"
                );
                return true;
            }
            assert!(!s.preview());
            TREE_POINTS.with_borrow_mut(|p| p.remove(&if last { 188601 } else { 188751 }));
            let key = if last { "ctrl-z" } else { "ctrl-y" };
            w.on_next_frame(move |w, cx| super::scripted_key(key, w, cx));
        }
        _ => unreachable!(),
    }
    false
}
