use super::{Cmd, Desk, TREE_POINTS, Window, live_button, scripted_key};
use crate::PaneTarget;
use gpui::{Context, EntityInputHandler, Focusable, MouseButton};
use std::{fs, path::Path};

const FIRST: &str = "Старт.md";
const LOST: &str = "Середина.md";
const LAST: &str = "Конец.md";
const BODY: &str = "Начало 🧭\n\n# Глава\nТекст\n\nБлок ^id\n\n## Завершение\nРезультат\n";
pub(super) const TICKS: usize = 82;
const TARGET: &str = "Цель.md";
const QUERY: &str = r"/Меридиан(?s:.*?)Горизонт/";
const MULTI: &str = "Меридиан 🧭\n> [!note]- Скрыто\n> Север\n> Юг\n\nГоризонт";
const DEST: &str = "Вступление\nМеридиан 🧭\n> [!note]- Скрыто\n> Север\n> Юг\n\nГоризонт\n\n> [!warning]- Отдельно\n> Запас\n";
fn result_click(w: &mut Window) {
    let pt = TREE_POINTS.with_borrow(|p| p[&197000]);
    w.on_next_frame(move |w, cx| super::live_click(pt, false, w, cx));
}
fn stale(s: &mut Desk, dir: &Path, w: &mut Window, cx: &mut Context<Desk>) {
    let results = s.v.find(QUERY, 0, false, || false);
    let hit = &results.groups[0].lines[0];
    let (back, ahead, count) = (s.back.clone(), s.ahead.clone(), s.tabs.len());
    let file = dir.join(TARGET);
    let changed = DEST.replace("Север", "Запад");
    fs::write(&file, &changed).unwrap();
    s.search_jump(TARGET.into(), hit.row, Some(hit), w, cx);
    assert_eq!(s.tabs[s.active].n.path, FIRST);
    assert_eq!(s.tabs.len(), count);
    assert_eq!(s.back, back);
    assert_eq!(s.ahead, ahead);
    assert!(s.status.contains("повторите поиск"), "{}", s.status);
    assert_eq!(fs::read_to_string(&file).unwrap(), changed);
    fs::write(file, DEST).unwrap();
}
const NOTE: &str = "Папка с длинным именем для проверки меню/Вложенная папка/Маршрут.md";
fn source() -> String {
    format!(
        "\u{feff}Начало 🧭\r\n{}{}Фонарь 🌈\r\n",
        "Строка\r\n".repeat(80),
        "🌱 текст ".repeat(18)
    )
}
pub(crate) fn probe(d: gpui::Stateful<gpui::Div>, distance: usize) -> gpui::Stateful<gpui::Div> {
    use gpui::prelude::*;
    d.relative().child(
        gpui::canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                let mask = w.content_mask().bounds;
                TREE_POINTS.with_borrow_mut(|p| {
                    let id = 198000 + distance;
                    p.remove(&id);
                    if bounds.size.height > gpui::px(0.)
                        && mask.contains(&bounds.center())
                        && bounds.top() >= mask.top() - gpui::px(1.)
                        && bounds.bottom() <= mask.bottom() + gpui::px(1.)
                    {
                        p.insert(id, bounds.center());
                    }
                });
            },
        )
        .absolute()
        .inset_0(),
    )
}

fn menu(id: usize, w: &mut Window) {
    let pt = TREE_POINTS.with_borrow(|p| p[&id]);
    w.on_next_frame(move |w, cx| live_button(pt, false, MouseButton::Right, w, cx));
}
fn paths(entries: &[vault::Visit]) -> Vec<&str> {
    entries.iter().map(vault::Visit::path).collect()
}

#[derive(Default)]
pub(super) struct Check(usize, usize);
impl Check {
    pub fn step(
        &mut self,
        root: &Path,
        s: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        if self.0 == TICKS {
            return true;
        }
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        let dir = root.join("history-menu");
        let removed = dir.join("moved.tmp");
        let row = |s: &Desk, cx: &Context<Desk>| s.tabs[s.active].e.read(cx).cursor_position().line;
        let selection = 0.."Начало 🧭".len();
        let long = root.join("long-history");
        let cross = root.join("cross-search");
        match self.0 {
            0 => {
                fs::create_dir(&dir).unwrap();
                for name in [FIRST, LOST, LAST] {
                    fs::write(dir.join(name), BODY).unwrap();
                }
                s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
                s.apply_layout(Default::default(), w, cx);
                s.workspace.header = true;
                s.edit_note(FIRST.into(), w, cx);
                s.tabs[s.active].e.update(cx, |e, cx| {
                    e.set_selected_range_with_direction(selection, true, cx)
                });
                s.navigate(LOST.into(), w, cx);
                s.navigate(LAST.into(), w, cx);
                s.open(LOST.into(), w, cx);
                s.close_active(w, cx);
                assert_eq!(s.tabs[s.active].n.path, LAST);
                assert_eq!(paths(&s.back), [FIRST, LOST]);
                fs::rename(dir.join(LOST), &removed).unwrap();
                s.action(Cmd::GoBack, w, cx);
                assert_eq!(paths(&s.back), [FIRST, LOST]);
                TREE_POINTS.with_borrow_mut(|p| {
                    p.remove(&12);
                    p.remove(&13);
                });
            }
            1 => menu(12, w),
            2 | 3 | 7 | 8 | 18 => w.on_next_frame(|w, cx| scripted_key("down", w, cx)),
            4 | 9 | 19 => w.on_next_frame(|w, cx| scripted_key("enter", w, cx)),
            5 => {
                assert_eq!(s.tabs[s.active].n.path, FIRST, "{}", s.status);
                assert_eq!(
                    s.tabs[s.active].e.read(cx).selections()[0],
                    (selection, true)
                );
                assert_eq!(paths(&s.ahead), [LAST, LOST]);
                assert!(s.back.is_empty());
            }
            6 => menu(13, w),
            10 => {
                assert_eq!(s.tabs[s.active].n.path, LAST, "{}", s.status);
                assert_eq!(paths(&s.back), [FIRST, LOST]);
                assert!(s.ahead.is_empty());
                fs::rename(&removed, dir.join(LOST)).unwrap();
                s.apply_layout(Default::default(), w, cx);
                s.edit_note(FIRST.into(), w, cx);
                s.tabs[s.active].e.update(cx, |e, cx| {
                    e.set_selected_range_with_direction(selection, true, cx)
                });
                let mark = vault::Bookmark::block(FIRST, BODY, 5).unwrap();
                s.action(Cmd::VisitMark(mark), w, cx);
                assert_eq!(row(s, cx), 5);
                assert_eq!(paths(&s.back), [FIRST]);
            }
            11 => {
                s.action(Cmd::GoBack, w, cx);
                assert_eq!(
                    s.tabs[s.active].e.read(cx).selections()[0],
                    (selection, true)
                );
                s.search_jump(FIRST.into(), 8, None, w, cx);
                assert_eq!(row(s, cx), 8);
                assert!(s.ahead.is_empty());
                s.action(Cmd::Outline, w, cx);
                let input = s.outline_panel.as_ref().unwrap();
                input.update(cx, |q, cx| q.set_value("Глава", w, cx));
                s.outline_enter(w, cx);
                assert_eq!(row(s, cx), 2, "{}", s.status);
                assert_eq!(paths(&s.back), [FIRST, FIRST]);
            }
            12 => {
                s.follow_query(PaneTarget::Active, FIRST.into(), Some(7), w, cx);
                assert_eq!(row(s, cx), 7);
                assert_eq!(paths(&s.back), [FIRST, FIRST, FIRST]);
                s.action(Cmd::GoBack, w, cx);
                assert_eq!(row(s, cx), 2);
            }
            13 => {
                s.action(Cmd::GoBack, w, cx);
                assert_eq!(row(s, cx), 8);
                s.search_jump(FIRST.into(), 8, None, w, cx);
                assert_eq!(paths(&s.back), [FIRST]);
                assert_eq!(s.ahead.len(), 2);
            }
            14 => {
                s.action(Cmd::GoBack, w, cx);
                assert_eq!(
                    s.tabs[s.active].e.read(cx).selections()[0],
                    (selection, true)
                );
                s.action(Cmd::GoForward, w, cx);
                assert_eq!(row(s, cx), 8);
            }
            15 => menu(12, w),
            16 => {}
            17 => {
                // Opening a different destination while the menu is up
                // invalidates its old list without making the editor lose focus.
                s.back.push(vault::Visit::Path(LAST.into()));
            }
            20 => {
                assert_eq!(s.tabs[s.active].n.path, FIRST);
                assert_eq!(row(s, cx), 8);
                assert_eq!(paths(&s.back), [FIRST, LAST]);
                assert!(s.status.contains("История изменилась"), "{}", s.status);
                for name in [FIRST, LOST, LAST] {
                    assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), BODY);
                }
                eprintln!(
                    "History menus skip unavailable both ways, reject stale selection, bookmark, outline, search and query OK"
                );
            }
            21 => {
                fs::create_dir_all(long.join(NOTE).parent().unwrap()).unwrap();
                fs::write(long.join(NOTE), source()).unwrap();
                s.enter_vault(vault::Vault::open(&long).unwrap(), w, cx);
                s.apply_layout(Default::default(), w, cx);
                s.workspace.header = true;
                s.left = false;
                s.right = false;
                s.edit_note(NOTE.into(), w, cx);
                for i in 1..=32 {
                    s.search_jump(NOTE.into(), i, None, w, cx);
                }
                assert_eq!(s.back.len(), 32);
                s.split_group(false, w, cx);
                s.switch_group(None, w, cx);
                assert_eq!(s.split.as_ref().unwrap().state.back.len(), 32);
                TREE_POINTS.with_borrow_mut(|p| {
                    p.remove(&188412);
                    p.remove(&198025);
                });
            }
            22 => menu(188412, w),
            23..=48 => {
                if self.0 == 23 {
                    TREE_POINTS.with_borrow(|p| {
                        assert!(p.contains_key(&198000) && !p.contains_key(&198025))
                    });
                }
                w.on_next_frame(|w, cx| scripted_key("down", w, cx));
            }
            49 => {
                let pos = TREE_POINTS.with_borrow(|p| p[&198025]);
                w.on_next_frame(move |w, cx| super::live_click(pos, false, w, cx));
            }
            50 => {
                assert_eq!(row(s, cx), 6, "{}", s.status);
                assert_eq!((s.back.len(), s.ahead.len()), (6, 26));
                assert!(s.split.as_ref().unwrap().state.back.is_empty());
                s.add_branch(true, w, cx);
                s.grid.branches[0].1.state.back = s.back.clone();
                TREE_POINTS.with_borrow_mut(|p| {
                    p.remove(&188312);
                });
            }
            51 => menu(188312, w),
            52 | 53 => w.on_next_frame(|w, cx| scripted_key("down", w, cx)),
            54 => w.on_next_frame(|w, cx| scripted_key("enter", w, cx)),
            55 => {
                assert_eq!(row(s, cx), 4, "{}", s.status);
                assert_eq!((s.back.len(), s.ahead.len()), (4, 2));
                assert_eq!(s.split.as_ref().unwrap().state.back.len(), 6);
                assert!(s.grid.branches[0].1.state.back.is_empty());
                eprintln!(
                    "History menus secondary clipped list, keyboard scroll, mouse pick and nested group OK"
                );
                s.apply_layout(Default::default(), w, cx);
                s.edit_note(NOTE.into(), w, cx);
                s.workspace.search.collapsed = false;
                s.tabs[s.active].e.update(cx, |e, cx| {
                    e.set_selected_range_with_direction(selection, true, cx)
                });
                w.on_next_frame(|w, cx| scripted_key("ctrl-shift-f", w, cx));
            }
            56 => {
                s.q.update(cx, |q, cx| q.set_value("Фонарь", w, cx));
                TREE_POINTS.with_borrow_mut(|p| {
                    p.remove(&197000);
                });
            }
            57 => {
                if s.term != "Фонарь" || s.results.is_none() {
                    return false;
                }
                assert_eq!(s.results.as_ref().unwrap().total, 1);
                let Some(pos) = TREE_POINTS.with_borrow(|p| p.get(&197000).copied()) else {
                    cx.notify();
                    return false;
                };
                w.on_next_frame(move |w, cx| super::live_click(pos, false, w, cx));
            }
            58 => {
                let e = s.tabs[s.active].e.read(cx);
                assert_eq!(&e.value()[e.selected_range()], "Фонарь", "{}", s.status);
                assert_eq!(row(s, cx), 81);
                w.on_next_frame(|w, cx| scripted_key("alt-left", w, cx));
            }
            59 => {
                assert_eq!(
                    s.tabs[s.active].e.read(cx).selections()[0],
                    (selection, true)
                );
                assert_eq!(s.term, "Фонарь");
                w.on_next_frame(|w, cx| scripted_key("alt-right", w, cx));
            }
            60 => {
                let e = s.tabs[s.active].e.read(cx);
                assert_eq!(&e.value()[e.selected_range()], "Фонарь");
                assert_eq!(fs::read_to_string(long.join(NOTE)).unwrap(), source());
                eprintln!(
                    "Search result click exact UTF-8 selection, reverse back and forward, BOM CRLF intact OK"
                );
            }
            61 => {
                fs::create_dir(&cross).unwrap();
                fs::write(cross.join(FIRST), BODY).unwrap();
                fs::write(cross.join(TARGET), DEST).unwrap();
                fs::write(cross.join(LAST), BODY).unwrap();
                s.enter_vault(vault::Vault::open(&cross).unwrap(), w, cx);
                s.apply_layout(Default::default(), w, cx);
                s.workspace.live = true;
                s.workspace.search.collapsed = false;
                s.edit_note(FIRST.into(), w, cx);
                assert!(!s.tabs.iter().any(|t| t.n.path == TARGET));
                stale(s, &cross, w, cx);
                let found = s.v.find("Запас", 0, false, || false);
                let hit = &found.groups[0].lines[0];
                s.search_jump(TARGET.into(), hit.row, Some(hit), w, cx);
                assert_eq!(s.tabs[s.active].n.path, TARGET);
                let e = s.tabs[s.active].e.read(cx);
                assert_eq!(&e.value()[e.selected_range()], "Запас");
                s.action(Cmd::GoBack, w, cx);
                stale(s, &cross, w, cx);
                assert_eq!(paths(&s.ahead), [TARGET]);
                eprintln!(
                    "Stale search refused before opening new or existing tab, both stacks intact OK"
                );
                s.open(TARGET.into(), w, cx);
                s.tabs[s.active]
                    .e
                    .update(cx, |e, cx| e.set_selected_range(0..0, cx));
            }
            62 => {
                let editor = &s.tabs[s.active].e;
                if !editor.read(cx).display_map().is_fold_candidate(2) {
                    return false;
                }
                editor.update(cx, |e, cx| {
                    e.set_folded(2, true, cx);
                    e.set_folded(8, true, cx);
                });
            }
            63 => {
                let map = s.tabs[s.active].e.read(cx).display_map();
                assert!(
                    map.is_buffer_line_hidden(3) && map.is_buffer_line_hidden(9),
                    "{:?}",
                    map.folded_ranges()
                );
                s.open(FIRST.into(), w, cx);
                s.tabs[s.active].e.update(cx, |e, cx| {
                    e.set_selected_range_with_direction(selection, true, cx)
                });
                w.on_next_frame(|w, cx| scripted_key("ctrl-shift-f", w, cx));
            }
            64 => {
                s.q.update(cx, |q, cx| q.set_value(QUERY, w, cx));
                TREE_POINTS.with_borrow_mut(|p| {
                    p.remove(&197000);
                });
            }
            65 => {
                if s.term != QUERY || s.results.is_none() {
                    return false;
                }
                assert_eq!(s.results.as_ref().unwrap().total, 1);
                if !TREE_POINTS.with_borrow(|p| p.contains_key(&197000)) {
                    cx.notify();
                    return false;
                }
                result_click(w);
            }
            66 | 67 | 71 => {
                assert_eq!(s.tabs[s.active].n.path, TARGET, "{}", s.status);
                let e = s.tabs[s.active].e.read(cx);
                assert_eq!(&e.value()[e.selected_range()], MULTI);
                let map = e.display_map();
                assert!(
                    !map.is_buffer_line_hidden(3) && map.is_buffer_line_hidden(9),
                    "{:?}",
                    map.folded_ranges()
                );
                assert_eq!(paths(&s.back), [FIRST]);
                assert!(s.ahead.is_empty());
                match self.0 {
                    66 => result_click(w),
                    67 => w.on_next_frame(|w, cx| scripted_key("alt-left", w, cx)),
                    _ => {
                        assert_eq!(fs::read_to_string(cross.join(TARGET)).unwrap(), DEST);
                        assert_eq!(fs::read_to_string(cross.join(FIRST)).unwrap(), BODY);
                        eprintln!(
                            "Cross-note multiline search unfolds only intersecting callout, repeat click, back and forward OK"
                        );
                    }
                }
            }
            68 => {
                assert_eq!(s.tabs[s.active].n.path, FIRST);
                assert_eq!(
                    s.tabs[s.active].e.read(cx).selections()[0],
                    (selection, true)
                );
                assert_eq!(paths(&s.ahead), [TARGET]);
                let tab = s.tabs.iter().find(|t| t.n.path == TARGET).unwrap();
                tab.e.update(cx, |e, cx| {
                    e.set_selected_range(0..0, cx);
                    e.set_folded(2, true, cx);
                });
            }
            69 => {
                let tab = s.tabs.iter().find(|t| t.n.path == TARGET).unwrap();
                assert!(tab.e.read(cx).display_map().is_buffer_line_hidden(3));
                w.on_next_frame(|w, cx| scripted_key("alt-right", w, cx));
            }
            70 => {}
            72 => {
                s.action(Cmd::GoBack, w, cx);
                assert_eq!(s.tabs[s.active].n.path, FIRST);
                s.open(LAST.into(), w, cx);
                let first = s.tabs[s.active].e.entity_id();
                s.open(FIRST.into(), w, cx);
                let target = s
                    .tabs
                    .iter()
                    .find(|t| t.n.path == TARGET)
                    .unwrap()
                    .e
                    .clone();
                target.update(cx, |e, cx| {
                    e.set_selected_range(0..0, cx);
                    e.set_folded(2, true, cx);
                });
                s.detach_group(
                    vec![first, target.entity_id()],
                    None,
                    Default::default(),
                    w,
                    cx,
                );
            }
            73..=79 => {
                let Some(&h) = s.popouts.first() else {
                    return false;
                };
                let active = s.window_tab(h).unwrap();
                let target = s
                    .tabs
                    .iter()
                    .find(|t| t.n.path == TARGET)
                    .unwrap()
                    .e
                    .clone();
                let other = active.e.clone();
                let blank = h
                    .update(cx, |_, other, cx| {
                        assert_eq!(other.display(cx).unwrap().id(), w.display(cx).unwrap().id());
                        crate::popout::window_input(other, cx).unwrap()
                    })
                    .unwrap();
                assert_eq!(s.tabs[s.active].n.path, FIRST);
                assert!(s.back.is_empty());
                assert_eq!(paths(&s.ahead), [TARGET]);
                assert_eq!(s.term, QUERY);
                let jump = |s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>| {
                    let hit = s.results.as_ref().unwrap().groups[0].lines[0].clone();
                    s.search_jump(TARGET.into(), hit.row, Some(&hit), w, cx);
                };
                match self.0 {
                    73 => {
                        assert_eq!(active.n.path, LAST);
                        stale(s, &cross, w, cx);
                        assert_eq!(s.window_tab(h).unwrap().e, other);
                        h.update(cx, |_, win, cx| {
                            assert!(other.read(cx).focus_handle(cx).is_focused(win));
                            other.update(cx, |e, cx| {
                                e.replace_and_mark_text_in_range(
                                    Some(0..0),
                                    "に",
                                    Some(1..1),
                                    win,
                                    cx,
                                )
                            });
                        })
                        .unwrap();
                        assert!(other.read(cx).is_composing());
                        jump(s, w, cx);
                        assert_eq!(s.window_tab(h).unwrap().e, other);
                        assert_eq!(target.read(cx).selected_range(), 0..0);
                        h.update(cx, |_, win, cx| {
                            other.update(cx, |e, cx| e.replace_text_in_range(None, "", win, cx));
                        })
                        .unwrap();
                        assert_eq!(other.read(cx).value().as_ref(), BODY);
                    }
                    74 => {
                        assert_eq!(active.n.path, LAST);
                        assert!(target.read(cx).display_map().is_buffer_line_hidden(3));
                        result_click(w);
                    }
                    75 | 79 => {
                        assert_eq!(active.e, target, "{}", s.status);
                        let e = target.read(cx);
                        assert_eq!(&e.value()[e.selected_range()], MULTI);
                        assert!(!e.display_map().is_buffer_line_hidden(3));
                        assert!(e.display_map().is_buffer_line_hidden(9));
                        let key = if self.0 == 75 {
                            "ctrl-t"
                        } else {
                            "ctrl-shift-w"
                        };
                        h.update(cx, |_, win, cx| {
                            assert!(target.read(cx).focus_handle(cx).is_focused(win));
                            win.on_next_frame(move |win, cx| scripted_key(key, win, cx))
                        })
                        .unwrap();
                    }
                    76 => {
                        // Ctrl+T is queued on the detached window's next frame.
                        // A tick in the main window is not a frame barrier.
                        if !s.window_blanks.contains_key(&h.window_id()) {
                            self.1 += 1;
                            assert!(
                                self.1 < 12,
                                "Popout Ctrl+T did not create a blank tab · {}",
                                s.status
                            );
                            return false;
                        }
                        assert_eq!(s.window_blanks[&h.window_id()], [true]);
                        h.update(cx, |_, win, cx| {
                            assert!(blank.read(cx).focus_handle(cx).is_focused(win));
                            blank.update(cx, |q, cx| {
                                q.replace_and_mark_text_in_range(
                                    Some(0..0),
                                    "に",
                                    Some(1..1),
                                    win,
                                    cx,
                                )
                            });
                        })
                        .unwrap();
                        assert!(blank.read(cx).is_composing());
                        jump(s, w, cx);
                        assert_eq!(s.window_blanks[&h.window_id()], [true]);
                        h.update(cx, |_, win, cx| {
                            assert!(blank.read(cx).is_composing());
                            assert!(blank.read(cx).focus_handle(cx).is_focused(win));
                            blank.update(cx, |q, cx| q.replace_text_in_range(None, "", win, cx));
                        })
                        .unwrap();
                        target.update(cx, |e, cx| e.set_selected_range(0..0, cx));
                    }
                    77 => result_click(w),
                    78 => assert_eq!(s.window_blanks[&h.window_id()], [false]),
                    _ => unreachable!(),
                }
            }
            80 => {
                if !s.popouts.is_empty() {
                    return false;
                }
                assert_eq!(s.tabs[s.active].n.path, FIRST);
                assert_eq!(paths(&s.ahead), [TARGET]);
                result_click(w);
            }
            81 => {
                assert_eq!(s.tabs[s.active].n.path, TARGET);
                let e = s.tabs[s.active].e.read(cx);
                assert_eq!(&e.value()[e.selected_range()], MULTI);
                assert!(e.focus_handle(cx).is_focused(w));
                assert_eq!(paths(&s.back), [FIRST]);
                assert!(s.ahead.is_empty());
                for (p, body) in [(FIRST, BODY), (LAST, BODY), (TARGET, DEST)] {
                    assert_eq!(fs::read_to_string(cross.join(p)).unwrap(), body);
                }
                eprintln!(
                    "Search detached background tab, stale disk, editor and blank IME, focus, history and return after close OK"
                );
            }
            _ => unreachable!(),
        }
        self.0 += 1;
        cx.notify();
        false
    }
}
