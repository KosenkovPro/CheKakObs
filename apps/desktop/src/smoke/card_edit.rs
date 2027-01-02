use super::{Cmd, Desk, TREE_POINTS, Window, live_click};
use gpui::{
    Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point, px,
};
thread_local! {
    static BEFORE_RESTORE:std::cell::RefCell<String>=const{std::cell::RefCell::new(String::new())};
    static DRAG:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    static ORIGIN:std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
}
use std::{fs, path::Path};
const BG: &str = "Фон.canvas";
const BG_BODY: &str = r#"{"nodes":[{"id":"g","type":"group","x":0,"y":0,"width":200,"height":120,"extra":{"n":1.00}}],"edges":[]}"#;
const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32"><circle cx="16" cy="16" r="15" fill="blue"/></svg>"#;
const IMG: &str = "Порт #1.svg";
const OBJECTS: &str = "Объекты.canvas";
const OBJ_RAW: &str = r#"{"custom":1.00,"nodes":[{"id":"a","type":"text","text":"А","x":0,"y":0,"width":80,"height":80},{"id":"b","type":"text","text":"Б","x":240,"y":0,"width":80,"height":80},{"id":"c","type":"text","text":"В","x":480,"y":0,"width":80,"height":80}],"edges":[{"id":"one","fromNode":"a","toNode":"b","extra":5},{"id":"two","fromNode":"b","toNode":"c","extra":6}]}"#;
const MANY: &str = "Версии.canvas";
const LINKS: &str = "Связи.canvas";
const LINKS_RAW: &str = r#"{"nodes":[{"id":"a","type":"text","x":0,"y":0,"width":80,"height":80,"text":"Порт"},{"id":"b","type":"text","x":280,"y":0,"width":80,"height":80,"text":"Маяк"},{"id":"c","type":"text","x":280,"y":160,"width":80,"height":80,"text":"Корабль"}],"edges":[{"id":"e","fromNode":"a","toNode":"b","future":{"label":"Путь"}}]}"#;
const GROUP: &str = "Группа.canvas";
const GROUP_RAW: &str = r#"{"nodes":[
{"id":"g","type":"group","x":0,"y":0,"width":220,"height":130,"extra":{"x":0}},
{"id":"inner","type":"group","x":10,"y":10,"width":70,"height":90},
{"id":"child","type":"text","x":20,"y":20,"width":50,"height":50,"text":"Порт"},
{"id":"outside","type":"text","x":205,"y":20,"width":60,"height":80,"text":"Маяк"}],
"edges":[{"id":"edge","fromNode":"child","toNode":"outside","future":1.00}]}"#;
fn moved_group() -> String {
    GROUP_RAW
        .replace(r#""x":0,"y":0"#, r#""x":32,"y":-16"#)
        .replace(r#""x":10,"y":10"#, r#""x":42,"y":-6"#)
        .replace(r#""x":20,"y":20"#, r#""x":52,"y":4"#)
}
const FILE: &str = "Правка.canvas";
const RAW: &str = "\u{feff}{\"future\":42,\r\n\"nodes\":[{\"id\":\"a\",\"x\":0,\"y\":0,\"width\":220,\"height\":130,\"type\":\"text\",\"text\":\"Порт\",\"extra\":{\"text\":\"Порт\"}}],\"edges\":[]}\r\n";
const TEXT: &str = "**Верфь**\n[[Цель]]";
pub(super) fn step(
    i: usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let dir = root.join("edit-card");
    let file = dir.join(FILE);
    let click = |id, w: &mut Window| {
        let Some(pt) = TREE_POINTS.with_borrow(|p| p.get(&id).copied()) else {
            return false;
        };
        TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id)));
        w.on_next_frame(move |w, cx| live_click(pt, false, w, cx));
        true
    };
    match i {
        0 => {
            fs::create_dir(&dir).unwrap();
            fs::write(&file, RAW).unwrap();
            fs::write(dir.join(BG), BG_BODY).unwrap();
            fs::write(dir.join(IMG), SVG).unwrap();
            fs::write(dir.join(GROUP), GROUP_RAW).unwrap();
            fs::write(dir.join(LINKS), LINKS_RAW).unwrap();
            fs::write(dir.join(MANY), RAW).unwrap();
            fs::write(dir.join("Цвет.canvas"), OBJ_RAW).unwrap();
            fs::write(
                dir.join("Линии.canvas"),
                OBJ_RAW.replace(
                    r#""fromNode":"b","toNode":"c""#,
                    r#""fromNode":"a","toNode":"b""#,
                ),
            )
            .unwrap();
            fs::write(dir.join(OBJECTS), OBJ_RAW).unwrap();
            fs::write(dir.join("Цель.md"), "Файл").unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.action(Cmd::Open(FILE.into()), w, cx);
        }
        1 | 3 | 11 => {
            let view = s.board.as_ref().unwrap();
            let pt = view.bounds.get().origin + view.screen(&view.data.nodes[0]).center();
            w.on_next_frame(move |w, cx| {
                if i == 11 {
                    use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput};
                    live_click(pt, false, w, cx);
                    w.on_next_frame(move |w, cx| {
                        w.dispatch_event(
                            PlatformInput::MouseDown(MouseDownEvent {
                                button: MouseButton::Left,
                                position: pt,
                                click_count: 2,
                                modifiers: Default::default(),
                                first_mouse: false,
                            }),
                            cx,
                        );
                        w.dispatch_event(
                            PlatformInput::MouseUp(MouseUpEvent {
                                button: MouseButton::Left,
                                position: pt,
                                click_count: 2,
                                modifiers: Default::default(),
                            }),
                            cx,
                        );
                    });
                } else {
                    super::counted_click(pt, gpui::MouseButton::Left, Default::default(), 2, w, cx)
                }
            })
        }
        2 => {
            assert!(s.board.as_ref().unwrap().card_input().is_some());
            w.on_next_frame(|w, cx| super::scripted_key("escape", w, cx));
        }
        4 | 12 => {
            let input = s.board.as_ref().unwrap().card_input().unwrap();
            input.update(cx, |v, cx| v.set_value(TEXT, w, cx));
            return click(145021, w);
        }
        5 => return click(145023, w),
        6 => {
            assert_eq!(
                s.board
                    .as_ref()
                    .unwrap()
                    .card_input()
                    .unwrap()
                    .read(cx)
                    .value()
                    .as_ref(),
                TEXT
            );
            return click(145021, w);
        }
        7 | 13 => {
            assert!(!TREE_POINTS.with_borrow(|p| p.contains_key(&145024)));
            assert_eq!(fs::read_to_string(&file).unwrap(), RAW);
            return click(145022, w);
        }
        8 => {
            fs::write(&file, format!("{RAW} ")).unwrap();
            return click(145024, w);
        }
        9 => {
            assert!(
                s.board
                    .as_ref()
                    .unwrap()
                    .card_error()
                    .unwrap()
                    .contains("Конфликт")
            );
            assert_eq!(fs::read_to_string(&file).unwrap(), format!("{RAW} "));
            return click(145020, w);
        }
        10 => {
            fs::write(&file, RAW).unwrap();
            s.action(Cmd::Split(false), w, cx);
        }
        14 => return click(145024, w),
        15 => {
            let view = s.board.as_ref().unwrap();
            let Some(crate::pane_file::Preview::Board(other)) = &s.split.as_ref().unwrap().file
            else {
                panic!("missing board")
            };
            if other.pending.is_some() {
                return false;
            }
            for board in [view, other.as_ref()] {
                assert_eq!(board.data.card_draft(FILE, "a").unwrap().text(), TEXT);
            }
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                RAW.replacen("\"Порт\"", "\"**Верфь**\\n[[Цель]]\"", 1)
            );
            eprintln!(
                "Canvas edit cancel, back, review, conflict, exact bytes and split reload OK"
            );
        }
        16 => s.board.as_mut().unwrap().zoom = 0.75,
        17 | 20 | 25 | 30 | 34 => {
            assert!(s.card_overlay(cx).is_none());
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id)));
            let view = s.board.as_ref().unwrap();
            let rect = view.screen(&view.data.nodes[0]);
            ORIGIN.set(Some(rect));
            let local = if i == 25 {
                point(rect.right() - px(7.), rect.bottom() - px(7.))
            } else {
                rect.center()
            };
            let start = view.bounds.get().origin + local;
            let scale = f32::from(rect.size.width) / view.data.nodes[0].width as f32;
            let delta = if i == 25 {
                point(px(-24.), px(16.))
            } else {
                point(px(32.), px(-16.))
            };
            let end = start + delta * scale;
            DRAG.set(Some(end));
            let button = if i == 30 {
                MouseButton::Middle
            } else {
                MouseButton::Left
            };
            let modifiers = gpui::Modifiers::default();
            w.on_next_frame(move |w, cx| {
                w.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: start,
                        pressed_button: None,
                        modifiers,
                    }),
                    cx,
                );
                w.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        position: start,
                        button,
                        click_count: 1,
                        first_mouse: false,
                        modifiers,
                    }),
                    cx,
                );
                w.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: end,
                        pressed_button: Some(button),
                        modifiers,
                    }),
                    cx,
                );
            })
        }
        18 | 21 | 26 | 31 | 35 => {
            let view = s.board.as_ref().unwrap();
            let before = ORIGIN.get().unwrap();
            let after = view.screen(&view.data.nodes[0]);
            let scale = f32::from(before.size.width) / if i == 31 { 196. } else { 220. };
            if i == 35 {
                let [_, inner, child, outside] =
                    std::array::from_fn(|j| view.screen(&view.data.nodes[j]));
                for (p, x, y) in [(inner, 42., -6.), (child, 52., 4.), (outside, 205., 20.)] {
                    assert!((p.left() - before.left() - px(x * scale)).abs() < px(0.1));
                    assert!((p.top() - before.top() - px(y * scale)).abs() < px(0.1));
                }
                assert_eq!(fs::read_to_string(dir.join(GROUP)).unwrap(), GROUP_RAW);
            }
            if i == 26 {
                assert_eq!(before.origin, after.origin);
                assert!((before.size.width - after.size.width - px(24. * scale)).abs() < px(0.1));
            } else {
                assert!(
                    (after.left() - before.left() - px(32. * scale)).abs() < px(0.1),
                    "{i} {before:?} {after:?}"
                );
            }
            ORIGIN.set(Some(after));
            let end = DRAG.get().unwrap();
            w.on_next_frame(move |w, cx| {
                w.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        position: end,
                        button: if i == 31 {
                            MouseButton::Middle
                        } else {
                            MouseButton::Left
                        },
                        click_count: 1,
                        modifiers: Default::default(),
                    }),
                    cx,
                );
            })
        }
        19 => {
            assert!(s.card_overlay(cx).is_some());
            return click(145020, w);
        }
        22 | 27 => {
            assert!(s.card_overlay(cx).is_some());
            assert_eq!(s.board.as_ref().unwrap().card_error(), None);
            assert!(!TREE_POINTS.with_borrow(|p| p.contains_key(&145024)));
            let raw = fs::read_to_string(&file).unwrap();
            assert!(raw.contains(if i == 22 {
                r#""x":0,"y":0"#
            } else {
                r#""width":220,"height":130"#
            }));
            return click(145022, w);
        }
        23 | 28 => return click(145024, w),
        24 | 29 | 32 => {
            let view = s.board.as_ref().unwrap();
            let Some(crate::pane_file::Preview::Board(other)) = &s.split.as_ref().unwrap().file
            else {
                panic!("missing board")
            };
            if other.pending.is_some() {
                return false;
            }
            let resized = i != 24;
            for board in [view, other.as_ref()] {
                let node = &board.data.nodes[0];
                assert_eq!((node.x, node.y), (32, -16));
                assert_eq!(
                    (node.width, node.height),
                    if resized { (196, 146) } else { (220, 130) }
                );
            }
            let mut raw = RAW
                .replacen("\"Порт\"", "\"**Верфь**\\n[[Цель]]\"", 1)
                .replace(r#""x":0,"y":0"#, r#""x":32,"y":-16"#);
            if resized {
                raw = raw.replace(r#""width":220,"height":130"#, r#""width":196,"height":146"#)
            }
            assert_eq!(fs::read_to_string(file).unwrap(), raw);
            let preview = ORIGIN.get().unwrap();
            let saved = view.screen(&view.data.nodes[0]);
            assert!(
                (saved.left() - preview.left()).abs() < px(0.2)
                    && (saved.top() - preview.top()).abs() < px(0.2),
                "{saved:?} {preview:?}"
            );
            if i == 24 {
                s.board.as_mut().unwrap().zoom = 1.25
            }
            if i == 32 {
                eprintln!(
                    "Canvas drag, cancel, resize, camera, middle-button pan and split bytes OK"
                )
            }
        }
        33 => s.action(Cmd::Open(GROUP.into()), w, cx),
        36 | 41 => {
            let view = s.board.as_ref().unwrap();
            assert_eq!(view.card_error(), None);
            assert!(!TREE_POINTS.with_borrow(|p| p.contains_key(&145024)));
            assert_eq!(
                fs::read_to_string(dir.join(GROUP)).unwrap(),
                if i == 36 {
                    GROUP_RAW.to_owned()
                } else {
                    moved_group()
                }
            );
            return click(145022, w);
        }
        37 | 42 => return click(145024, w),
        38 => {
            let view = s.board.as_ref().unwrap();
            assert_eq!(view.path, GROUP);
            assert_eq!(fs::read_to_string(dir.join(GROUP)).unwrap(), moved_group());
            let saved = view.screen(&view.data.nodes[0]);
            let preview = ORIGIN.get().unwrap();
            assert!(
                (saved.left() - preview.left()).abs() < px(0.2)
                    && (saved.top() - preview.top()).abs() < px(0.2)
            );
        }
        39 => {
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id)));
            let view = s.board.as_ref().unwrap();
            let pt = view.bounds.get().origin + view.screen(&view.data.nodes[0]).center();
            w.on_next_frame(move |w, cx| {
                super::counted_click(pt, MouseButton::Left, Default::default(), 2, w, cx)
            })
        }
        40 => {
            let input = s.board.as_ref().unwrap().card_input().unwrap();
            input.update(cx, |v, cx| v.set_value("Гавань", w, cx));
            return click(145021, w);
        }
        43 => {
            let view = s.board.as_ref().unwrap();
            assert_eq!(view.data.card_draft(GROUP, "g").unwrap().text(), "Гавань");
            assert_eq!(
                fs::read_to_string(dir.join(GROUP)).unwrap(),
                moved_group().replace(r#""extra":{"x":0}"#, r#""extra":{"x":0},"label":"Гавань""#)
            );
            eprintln!("Canvas nested group drag, partial overlap, label insert and exact bytes OK")
        }
        44 => s.action(Cmd::Open(LINKS.into()), w, cx),
        45 | 50 => {
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id)));
            let view = s.board.as_ref().unwrap();
            let a = view.screen(&view.data.nodes[0]);
            let b = view.screen(&view.data.nodes[1]);
            let pt = view.bounds.get().origin
                + (a.center() + b.center()) * 0.5
                + point(px(0.), px(if i == 50 { 9. } else { 2. }));
            w.on_next_frame(move |w, cx| {
                super::counted_click(pt, MouseButton::Left, Default::default(), 2, w, cx)
            })
        }
        46 | 51 => {
            let input = s.board.as_ref().unwrap().card_input().unwrap();
            assert_eq!(
                input.read(cx).value().as_ref(),
                if i == 46 { "" } else { "Путь" }
            );
            input.update(cx, |v, cx| {
                v.set_value(if i == 46 { "Путь" } else { "Курс" }, w, cx)
            });
            return click(145021, w);
        }
        47 | 52 => {
            assert_eq!(s.board.as_ref().unwrap().card_error(), None);
            return click(145022, w);
        }
        48 | 53 => return click(145024, w),
        49 | 54 => {
            let view = s.board.as_ref().unwrap();
            let name = if i == 49 { "Путь" } else { "Курс" };
            assert_eq!(view.data.edges[0].label.as_deref(), Some(name));
            let expected = LINKS_RAW.replace("}}]}", &format!("}},\"label\":\"{name}\"}}]}}"));
            assert_eq!(fs::read_to_string(dir.join(LINKS)).unwrap(), expected);
            if i == 54 {
                eprintln!("Canvas edge line and label hits, insert, rename and exact bytes OK")
            }
        }
        55 | 58 | 64 => {
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id)));
            let v = s.board.as_ref().unwrap();
            let origin = v.bounds.get().origin;
            let [a, b, c] = std::array::from_fn(|j| v.screen(&v.data.nodes[j]));
            let start = origin
                + if i == 64 {
                    point(b.left(), b.center().y)
                } else {
                    point(a.center().x, a.bottom())
                };
            let end = origin
                + if i == 64 {
                    point(c.center().x, c.top())
                } else {
                    point(c.left(), c.center().y)
                };
            DRAG.set(Some(end));
            w.on_next_frame(move |w, cx| {
                w.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: start,
                        pressed_button: None,
                        modifiers: Default::default(),
                    }),
                    cx,
                );
                w.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        position: start,
                        button: MouseButton::Left,
                        click_count: 1,
                        first_mouse: false,
                        modifiers: Default::default(),
                    }),
                    cx,
                );
                w.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: end,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Default::default(),
                    }),
                    cx,
                );
            })
        }
        56 | 59 | 65 => {
            let end = DRAG.get().unwrap();
            let view = s.board.as_ref().unwrap();
            let curve = view.preview_for_test();
            assert_eq!(curve[3] + view.bounds.get().origin, end);
            assert!(curve[1] != curve[0]);
            w.on_next_frame(move |w, cx| {
                w.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        position: end,
                        button: MouseButton::Left,
                        click_count: 1,
                        modifiers: Default::default(),
                    }),
                    cx,
                );
            })
        }
        57 => return click(145020, w),
        60 | 66 => {
            let v = s.board.as_ref().unwrap();
            assert_eq!(v.card_error(), None);
            assert!(!TREE_POINTS.with_borrow(|p| p.contains_key(&145024)));
            assert_eq!(v.data.edges.len(), if i == 60 { 1 } else { 2 });
            assert_eq!(v.data.edges[0].to_node, "b");
            if i == 60 {
                let expected = LINKS_RAW.replace("}}]}", r#"},"label":"Курс"}]}"#);
                assert_eq!(fs::read_to_string(dir.join(LINKS)).unwrap(), expected)
            }
            return click(145022, w);
        }
        61 | 67 => return click(145024, w),
        62 | 68 => {
            use vault::board::Side;
            let v = s.board.as_ref().unwrap();
            assert_eq!(v.data.edges.len(), 2);
            let fresh = &v.data.edges[1];
            assert_eq!((&*fresh.from_node, &*fresh.to_node), ("a", "c"));
            assert_eq!(
                (fresh.from_side, fresh.to_side),
                (Some(Side::Bottom), Some(Side::Left))
            );
            let old = &v.data.edges[0];
            assert_eq!(old.id, "e");
            assert_eq!(old.label.as_deref(), Some("Курс"));
            if i == 68 {
                assert_eq!(
                    (&*old.from_node, &*old.to_node, old.to_side),
                    ("a", "c", Some(Side::Top))
                );
                assert!(
                    fs::read_to_string(dir.join(LINKS))
                        .unwrap()
                        .contains(r#""future":{"label":"Путь"}"#)
                );
                eprintln!("Canvas wire cancel, create, select, redirect and preserve label OK")
            }
        }
        63 => {
            let v = s.board.as_ref().unwrap();
            let [a, b] = std::array::from_fn(|j| v.screen(&v.data.nodes[j]));
            let pt = v.bounds.get().origin + (a.center() + b.center()) * 0.5;
            w.on_next_frame(move |w, cx| live_click(pt, false, w, cx))
        }
        69 => {
            BEFORE_RESTORE.replace(fs::read_to_string(dir.join(LINKS)).unwrap());
            return click(145030, w);
        }
        70 | 72 | 78 => return click(145043, w),
        71 => {
            let Some(report) = s.board.as_ref().unwrap().history_preview() else {
                return false;
            };
            assert!(
                report.contains("Курс")
                    && report.contains("future")
                    && report.contains("Связи · 2 → 1")
            );
            return click(145032, w);
        }
        73 | 79 | 84 => {
            let Some(report) = s.board.as_ref().unwrap().history_preview() else {
                return false;
            };
            assert!(!TREE_POINTS.with_borrow(|p| p.contains_key(&145034)));
            assert!(report.contains("future"));
            if i == 84 {
                assert!(report.contains("Связи · 1 → 2"))
            }
            return click(145033, w);
        }
        74 => {
            let raw = BEFORE_RESTORE.with_borrow(Clone::clone);
            assert_eq!(fs::read_to_string(dir.join(LINKS)).unwrap(), raw);
            if !TREE_POINTS.with_borrow(|p| p.contains_key(&145034)) {
                return false;
            }
            fs::write(dir.join(LINKS), format!("{raw} ")).unwrap();
            return click(145034, w);
        }
        75 => {
            assert!(s.board.as_ref().unwrap().history_conflict());
            let raw = BEFORE_RESTORE.with_borrow(Clone::clone);
            assert_eq!(
                fs::read_to_string(dir.join(LINKS)).unwrap(),
                format!("{raw} ")
            );
            fs::write(dir.join(LINKS), raw).unwrap();
            w.on_next_frame(|w, cx| super::scripted_key("escape", w, cx));
        }
        76 => {
            assert!(s.card_overlay(cx).is_none());
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145031..=145051).contains(id)));
        }
        77 | 82 => return click(145030, w),
        80 | 85 => return click(145034, w),
        81 => {
            assert_eq!(fs::read_to_string(dir.join(LINKS)).unwrap(), LINKS_RAW);
            let edges = &s.board.as_ref().unwrap().data.edges;
            assert_eq!(edges.len(), 1);
            assert!(edges[0].label.is_none());
        }
        83 => return click(145040, w),
        86 => {
            assert_eq!(
                fs::read_to_string(dir.join(LINKS)).unwrap(),
                BEFORE_RESTORE.with_borrow(Clone::clone)
            );
            let edges = &s.board.as_ref().unwrap().data.edges;
            assert_eq!(edges.len(), 2);
            assert_eq!(edges[0].label.as_deref(), Some("Курс"));
            eprintln!(
                "Canvas history select, back, conflict, restore oldest and undo exact bytes OK"
            );
        }
        87 => {
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145030..=145051).contains(id)));
            for n in 1..=13 {
                let draft = s.v.board(MANY).unwrap().card_draft(MANY, "a").unwrap();
                let text = format!("{n} {}", "Маяк 🌊 ".repeat(800));
                let plan = s.v.plan_card_text(&draft, &text).unwrap();
                s.v.apply_card(&plan, true).unwrap();
            }
            BEFORE_RESTORE.replace(fs::read_to_string(dir.join(MANY)).unwrap());
            s.action(Cmd::Open(MANY.into()), w, cx);
        }
        88 => return click(145030, w),
        89 => return click(145036, w),
        90 => {
            assert_eq!(s.board.as_ref().unwrap().history_position(), Some((12, 0)));
            return click(145040, w);
        }
        91 => {
            let Some(report) = s.board.as_ref().unwrap().history_preview() else {
                return false;
            };
            assert!(report.contains("Маяк 🌊") && report.len() > 8192);
            return click(145036, w);
        }
        92 => {
            assert_eq!(s.board.as_ref().unwrap().history_position(), Some((12, 1)));
            return click(145035, w);
        }
        93 => {
            assert_eq!(s.board.as_ref().unwrap().history_position(), Some((12, 0)));
            return click(145032, w);
        }
        94 => return click(145035, w),
        95 => {
            assert_eq!(s.board.as_ref().unwrap().history_position(), Some((0, 0)));
            return click(145031, w);
        }
        96 => {
            assert!(s.card_overlay(cx).is_none());
            assert_eq!(
                fs::read_to_string(dir.join(MANY)).unwrap(),
                BEFORE_RESTORE.with_borrow(Clone::clone)
            );
            eprintln!(
                "Canvas history 13 versions, UTF-8 comparison pages and close without writes OK"
            )
        }
        97 => {
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id)));
            s.action(Cmd::Open(OBJECTS.into()), w, cx)
        }
        98 | 103 | 109 | 132 | 138 | 145 => {
            let view = s.board.as_ref().unwrap();
            let a = view.screen(&view.data.nodes[0]);
            let b = view.screen(&view.data.nodes[1]);
            let pt = view.bounds.get().origin
                + if matches!(i, 103 | 138 | 145) {
                    (a.center() + b.center()) * 0.5
                } else {
                    b.center()
                };
            w.on_next_frame(move |w, cx| live_click(pt, false, w, cx))
        }
        99 | 110 => w.on_next_frame(|w, cx| super::scripted_key("delete", w, cx)),
        100 | 105 | 111 | 121 => {
            let view = s.board.as_ref().unwrap();
            let Some(token) = view.object_preview() else {
                return false;
            };
            assert!(!TREE_POINTS.with_borrow(|p| p.contains_key(&145024)));
            assert_eq!(
                token.matches("edges[").count(),
                match i {
                    100 => 2,
                    121 => 0,
                    _ => 1,
                }
            );
            assert_eq!(token.matches("nodes[").count(), usize::from(i != 105));
            if i == 100 {
                assert!(token.contains("extra"));
                return click(145020, w);
            }
            return click(145022, w);
        }
        101 => assert_eq!(fs::read_to_string(dir.join(OBJECTS)).unwrap(), OBJ_RAW),
        102 => TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id))),
        104 | 120 => return click(145061, w),
        106 | 112 | 117 | 122 => return click(145024, w),
        107 => {
            let board = &s.board.as_ref().unwrap().data;
            assert_eq!(board.nodes.len(), 3);
            assert_eq!(board.edges.len(), 1);
            assert_eq!(board.edges[0].id, "two");
        }
        108 => TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id))),
        113 => {
            let board = &s.board.as_ref().unwrap().data;
            assert!(board.edges.is_empty());
            assert_eq!(board.nodes.len(), 2);
            assert!(!board.index.contains_key("b"));
            BEFORE_RESTORE.replace(fs::read_to_string(dir.join(OBJECTS)).unwrap());
            return click(145060, w);
        }
        114 => return click(145064, w),
        115 => {
            let input = s.board.as_ref().unwrap().card_input().unwrap();
            if input.read(cx).value().as_ref() != "Цель.md" {
                input.update(cx, |v, cx| v.set_value("Цель.md", w, cx));
                TREE_POINTS.with_borrow_mut(|p| p.remove(&145021));
                return false;
            }
            return click(145021, w);
        }
        116 => {
            let view = s.board.as_ref().unwrap();
            assert_eq!(view.card_error(), None);
            let Some(token) = view.object_preview() else {
                return false;
            };
            assert!(token.contains(r#""file":"Цель.md""#));
            return click(145022, w);
        }
        118 => {
            let board = &s.board.as_ref().unwrap().data;
            assert_eq!(board.nodes.len(), 3);
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id)));
        }
        119 => {
            let v = s.board.as_ref().unwrap();
            let pt = v.bounds.get().origin + v.screen(&v.data.nodes[2]).center();
            w.on_next_frame(move |w, cx| live_click(pt, false, w, cx))
        }
        123 => {
            assert_eq!(
                fs::read_to_string(dir.join(OBJECTS)).unwrap(),
                BEFORE_RESTORE.with_borrow(Clone::clone)
            );
            assert_eq!(fs::read_to_string(dir.join("Цель.md")).unwrap(), "Файл");
            eprintln!(
                "Canvas remove preview cancel, edge delete, cascade, add and remove file card without touching file OK"
            )
        }
        124 => {
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id)));
            assert!(
                s.commands("Создать холст")
                    .iter()
                    .any(|(_, c)| matches!(c, Cmd::NewCanvas))
            );
            s.action(Cmd::NewCanvas, w, cx);
        }
        125 => {
            s.picker
                .as_ref()
                .unwrap()
                .input
                .update(cx, |v, cx| v.set_value("Новый", w, cx));
            w.on_next_frame(|w, cx| super::scripted_key("enter", w, cx));
        }
        126 => {
            let Some(v) = s.board.as_ref().filter(|v| v.path == "Новый.canvas") else {
                return false;
            };
            assert!(v.data.nodes.is_empty());
            return click(145060, w);
        }
        127 => {
            let input = s.board.as_ref().unwrap().card_input().unwrap();
            input.update(cx, |v, cx| v.set_value("Старт", w, cx));
            return click(145021, w);
        }
        128 => {
            let Some(token) = s.board.as_ref().unwrap().object_preview() else {
                return false;
            };
            assert!(token.contains("Старт"));
            return click(145022, w);
        }
        129 => return click(145024, w),
        130 => {
            assert_eq!(s.v.board("Новый.canvas").unwrap().nodes.len(), 1);
            assert!(
                fs::read_to_string(dir.join("Новый.canvas"))
                    .unwrap()
                    .contains("Старт")
            );
            eprintln!("Canvas new command and first text card OK")
        }
        131 => {
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id)));
            s.action(Cmd::Open("Цвет.canvas".into()), w, cx)
        }
        133 | 139 | 146 => return click(145066, w),
        134 => return click(145073, w),
        135 | 141 | 148 => return click(145021, w),
        136 | 142 | 149 => {
            let Some(token) = s.board.as_ref().unwrap().object_preview() else {
                return false;
            };
            assert!(
                token.contains(match i {
                    136 => "Цвет · 4",
                    142 => "#feC210",
                    _ => "по умолчанию",
                }),
                "{token}"
            );
            if i != 136 {
                assert!(token.contains("↔"))
            }
            return click(145022, w);
        }
        137 | 143 | 150 => return click(145024, w),
        140 => {
            let v = s.board.as_ref().unwrap();
            assert_eq!(v.data.nodes[1].color.as_deref(), Some("4"));
            v.card_input()
                .unwrap()
                .update(cx, |v, cx| v.set_value("#feC210", w, cx));
            return click(145083, w);
        }
        144 | 151 => {
            let b = s.v.board("Цвет.canvas").unwrap();
            assert_eq!(b.edges[0].color.as_deref(), (i == 144).then_some("#feC210"));
            assert_eq!(
                b.style_draft("Цвет.canvas", "one", true).unwrap().arrows(),
                Some([true, true])
            );
            assert!(b.edges[1].color.is_none());
            assert!(
                fs::read_to_string(dir.join("Цвет.canvas"))
                    .unwrap()
                    .contains(r#""extra":5"#)
            );
            if i == 151 {
                eprintln!("Canvas palette, custom line color, arrows and reset OK")
            }
        }
        147 => return click(145076, w),
        152 => {
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id)));
            s.action(Cmd::Open("Линии.canvas".into()), w, cx)
        }
        153..=156 => {
            let v = s.board.as_ref().unwrap();
            let pt = v.bounds.get().origin
                + (v.screen(&v.data.nodes[0]).center() + v.screen(&v.data.nodes[1]).center()) * 0.5;
            w.on_next_frame(move |w, cx| {
                super::click_modifiers(
                    pt,
                    MouseButton::Left,
                    gpui::Modifiers {
                        alt: i != 153,
                        ..Default::default()
                    },
                    w,
                    cx,
                )
            })
        }
        157 => return click(145061, w),
        158 => {
            let Some(token) = s.board.as_ref().unwrap().object_preview() else {
                return false;
            };
            assert!(token.contains("one") && !token.contains("two"), "{token}");
            return click(145022, w);
        }
        159 => return click(145024, w),
        160 => {
            let board = s.v.board("Линии.canvas").unwrap();
            assert_eq!(board.edges.len(), 1);
            assert_eq!(board.edges[0].id, "two");
            eprintln!("Canvas coincident edge Alt cycle and targeted removal OK")
        }
        161 => {
            TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145020..=145098).contains(id)));
            s.action(Cmd::Open(BG.into()), w, cx)
        }
        162 | 175 | 181 => {
            let v = s.board.as_ref().unwrap();
            assert_eq!(v.path, BG);
            if i != 162 {
                let bg = v.data.background_draft(BG, "g").unwrap();
                assert_eq!(bg.image(), IMG);
                assert_eq!(
                    bg.mode().unwrap().key(),
                    if i == 175 { "repeat" } else { "ratio" }
                );
                if s.pictures.board_image(IMG).is_none() {
                    return false;
                }
            }
            let pt = v.bounds.get().origin + v.screen(&v.data.nodes[0]).center();
            w.on_next_frame(move |w, cx| live_click(pt, false, w, cx))
        }
        163 | 176 | 182 => return click(145090, w),
        164 => return click(145095, w),
        165 => return click(145093, w),
        166 | 172 | 178 | 184 => return click(145021, w),
        167 | 173 | 179 | 185 => {
            let Some(token) = s.board.as_ref().unwrap().object_preview() else {
                return false;
            };
            assert!(
                token.contains(match i {
                    179 => "ratio",
                    185 => "Без фона",
                    _ => "repeat",
                }),
                "{token}"
            );
            return click(145022, w);
        }
        168 => fs::write(dir.join(IMG), SVG.replace("blue", "lime")).unwrap(),
        169 | 174 | 180 | 186 => return click(145024, w),
        170 => {
            let v = s.board.as_ref().unwrap();
            assert!(v.card_error().unwrap().contains("Изображение изменилось"));
            assert_eq!(fs::read_to_string(dir.join(BG)).unwrap(), BG_BODY);
        }
        171 => return click(145023, w),
        177 => return click(145092, w),
        183 => return click(145094, w),
        187 => {
            assert_eq!(fs::read_to_string(dir.join(BG)).unwrap(), BG_BODY);
            assert_eq!(
                fs::read_to_string(dir.join(IMG)).unwrap(),
                SVG.replace("blue", "lime")
            );
            eprintln!(
                "Canvas background image choice, stale preview, repeat, ratio and exact reset OK"
            )
        }
        _ => unreachable!(),
    }
    true
}
