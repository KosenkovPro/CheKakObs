use super::{Cmd, Desk, TREE_POINTS, Window, live_click};
use gpui::{Context, Focusable};
use std::{fs, path::Path};
const EDIT: &str = "Редактор.md";
const BOARD: &str = "Карта.canvas";
const NOTE: &str = "Поиск.md";
const QUERY: &str = "file:Карта.canvas Верфь";
const BODY: &str = "\u{feff}# Проверка\r\n\r\n```query\r\nfile:Карта.canvas Верфь\r\n```\r\n";
const DATA: &str = r#"{"nodes":[{"id":"wharf","x":100,"y":0,"width":200,"height":120,"type":"text","text":"Верфь","future":42}],"edges":[]}"#;
pub(super) const TICKS: usize = 500;
const RICH: &str = r##"{"nodes":[
{"id":"card-link","x":0,"y":0,"width":320,"height":210,"type":"text","text":"# Корабль\n- [x] **Готово**\n📍 [[./Цель|На берег]] и `[[Код]]`","future":{"color":15}},
{"id":"note-link","x":340,"y":0,"width":320,"height":210,"type":"file","file":"Заметки/Источник.md","subpath":"#Раздел"},
{"id":"image","x":0,"y":230,"width":320,"height":135,"type":"text","text":"![[../Маяк.svg|100]]"},
{"id":"same-image","x":340,"y":230,"width":320,"height":135,"type":"text","text":"![80x60](../Маяк.svg)"}],"edges":[]}"##;
const SOURCE: &str = "\u{feff}---\r\nkey: value\r\n---\r\n# Раздел\r\n_Ветер_ [К маяку](./Цель.md)\r\n# Конец\r\nНе включать\r\n";
const MAP: &str = "Холсты/Тест.canvas";
const ORIGIN: &str = "Заметки/Источник.md";
use std::{cell::Cell, time::Instant};
thread_local! {
    static LINKS:std::cell::RefCell<std::collections::HashMap<String,(gpui::TextLayout,usize)>>=Default::default();
    static START:Cell<Option<Instant>>=const{Cell::new(None)};
    static PAINT:Cell<Option<u128>>=const{Cell::new(None)};
}
pub(crate) fn remember_link(id: &str, layout: gpui::TextLayout, offset: usize) {
    LINKS.with_borrow_mut(|m| m.insert(id.into(), (layout, offset)));
}
pub(crate) fn painted() {
    if let Some(start) = START.take() {
        PAINT.set(Some(start.elapsed().as_micros()));
    }
}
#[derive(Default)]
pub(super) struct Check(usize, usize);
impl Check {
    pub(super) fn step(
        &mut self,
        root: &Path,
        s: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        if self.0 == 428 {
            return true;
        }
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        self.1 += 1;
        assert!(
            self.1 < 24,
            "Canvas click step {} · {} · active={} · preview={:?}",
            self.0,
            s.status,
            w.is_window_active(),
            s.hover.as_ref().map(|h| (h.position, h.result.is_some()))
        );
        if s.pending_hit.is_some() || s.board.as_ref().is_some_and(|v| v.pending.is_some()) {
            return false;
        }
        // Exercise cancellation and replay without moving the system focus.
        if self.0 == 388 && self.1 == 1 && s.hover.is_some() {
            super::group_preview::interrupted(s, w);
            s.dismiss_hover(cx);
        }
        if self.0 >= 384 && super::group_preview::resume(self.0, s, w, cx) {
            return false;
        }
        if self.0 >= 57 {
            if !(if self.0 >= 414 {
                super::pdf_preview::step(self.0 - 414, root, s, w, cx)
            } else if self.0 >= 399 {
                super::image_preview::step(self.0 - 399, root, s, w, cx)
            } else if self.0 >= 384 {
                super::group_preview::step(self.0 - 384, root, s, w, cx)
            } else if self.0 >= 370 {
                super::group_hits::step(self.0 - 370, root, s, w, cx)
            } else if self.0 >= 356 {
                super::live_tags::step(self.0 - 356, root, s, w, cx)
            } else if self.0 >= 334 {
                super::document_links::step(self.0 - 334, root, s, w, cx)
            } else if self.0 >= 307 {
                super::live_bases::step(self.0 - 307, root, s, w, cx)
            } else if self.0 >= 291 {
                super::base_rows::step(self.0 - 291, root, s, w, cx)
            } else if self.0 >= 275 {
                super::inline_bases::step(self.0 - 275, root, s, w, cx)
            } else if self.0 >= 87 {
                super::card_edit::step(self.0 - 87, root, s, w, cx)
            } else {
                super::base_rename::step(self.0 - 57, root, s, w, cx)
            }) {
                return false;
            }
            self.0 += 1;
            self.1 = 0;
            cx.notify();
            return false;
        }
        if self.0 >= 30 {
            let dir = root.join("large-canvas");
            match self.0 {
                30 => {
                    fs::create_dir(&dir).unwrap();
                    fs::write(dir.join(BOARD), crate::board::limits::fixture()).unwrap();
                    fs::write(dir.join(NOTE), BODY).unwrap();
                    s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
                    s.apply_layout(Default::default(), w, cx);
                    s.edit_note(NOTE.into(), w, cx);
                    s.action(Cmd::Read, w, cx);
                    s.split_group(false, w, cx);
                    s.left = false;
                    s.right = false;
                }
                31 | 32 => {
                    let Some(results) = s.split.as_ref().unwrap().embeds.blocks.result(0) else {
                        return false;
                    };
                    let hit = results.groups[0].lines[0].clone();
                    s.open_canvas_match(
                        BOARD.into(),
                        &hit,
                        Some(crate::PaneTarget::Secondary),
                        w,
                        cx,
                    );
                    assert!(s.pending_hit.is_some() && s.board.is_none());
                    if self.0 == 31 {
                        // Replace the source query while the worker is in flight.
                        s.split.as_mut().unwrap().embeds.blocks.page(0, 0);
                        s.status = "Источник изменился".into();
                    } else {
                        assert_eq!(s.status, "Источник изменился");
                        s.action(Cmd::SwitchGroup, w, cx);
                        assert!(s.pending_hit.is_none());
                    }
                }
                33 => {
                    assert!(s.board.is_none() && s.boards.is_empty());
                    eprintln!("Canvas background query replacement and group switch OK");
                    TREE_POINTS.with_borrow_mut(|p| p.remove(&188512));
                }
                34 => {
                    let Some(pt) = TREE_POINTS.with_borrow(|p| p.get(&188512).copied()) else {
                        return false;
                    };
                    w.on_next_frame(move |w, cx| {
                        START.set(Some(Instant::now()));
                        live_click(pt, false, w, cx);
                    });
                }
                35 => {
                    let Some(us) = PAINT.take() else { return false };
                    let v = s.board.as_ref().unwrap();
                    assert_eq!(v.marked, Some(vault::CanvasMatch::Edge("e5999".into())));
                    let a = v.screen(&v.data.nodes[2999]);
                    let b = v.screen(&v.data.nodes[2998]);
                    let delta = a.union(&b).center()
                        - gpui::point(v.bounds.get().size.width, v.bounds.get().size.height) * 0.5;
                    assert!(
                        delta.x.abs() < gpui::px(2.)
                            && (delta.y - gpui::px(24.)).abs() < gpui::px(2.)
                    );
                    assert_eq!(
                        fs::read(dir.join(BOARD)).unwrap(),
                        crate::board::limits::fixture().as_bytes()
                    );
                    eprintln!("Canvas 8 MiB centered edge click_to_paint_us={us}");
                }
                36 => {
                    s.apply_layout(Default::default(), w, cx);
                    s.left = false;
                    s.right = false;
                    s.edit_note(NOTE.into(), w, cx);
                    let start = Instant::now();
                    START.set(Some(start));
                    s.action(Cmd::Open(BOARD.into()), w, cx);
                    let elapsed = start.elapsed().as_micros();
                    let view = s.board.as_ref().unwrap();
                    assert!(view.pending.is_some() && view.data.nodes.is_empty());
                    assert!(s.status.contains("Загрузка холста"));
                    eprintln!("Canvas 8 MiB direct dispatch_us={elapsed}");
                }
                37 => {
                    let Some(us) = PAINT.take() else { return false };
                    let view = s.board.as_ref().unwrap();
                    assert_eq!((view.data.nodes.len(), view.data.edges.len()), (3000, 6000));
                    assert!(s.status.contains("3000"));
                    assert!(s.view_focus.is_focused(w));
                    eprintln!("Canvas 8 MiB direct paint_us={us}");
                    s.action(Cmd::Close, w, cx);
                    s.action(Cmd::Open(BOARD.into()), w, cx);
                    assert!(s.board.as_ref().unwrap().pending.is_some());
                    s.action(Cmd::Close, w, cx);
                    s.edit_note(NOTE.into(), w, cx);
                }
                38 => {
                    assert!(s.board.is_none() && s.boards.is_empty());
                    assert!(s.tabs[s.active].e.read(cx).focus_handle(cx).is_focused(w));
                    s.action(Cmd::Open(BOARD.into()), w, cx);
                    assert!(s.board.as_ref().unwrap().pending.is_some());
                    // Same relative path in a different vault. Never install old results.
                    let other = root.join("canvas-replacement");
                    fs::create_dir(&other).unwrap();
                    fs::write(other.join(BOARD), DATA).unwrap();
                    fs::write(other.join(NOTE), BODY).unwrap();
                    s.enter_vault(vault::Vault::open(&other).unwrap(), w, cx);
                    s.apply_layout(Default::default(), w, cx);
                    s.edit_note(NOTE.into(), w, cx);
                    s.action(Cmd::Open(BOARD.into()), w, cx);
                    s.action(Cmd::Split(false), w, cx);
                    let view = s.board.as_mut().unwrap();
                    assert!(view.pending.is_some());
                    view.magnify(2., gpui::point(gpui::px(30.), gpui::px(-10.)));
                    assert!(s.save_session(w, cx), "{:?}", s.layout_error);
                    s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
                    assert!(s.board.as_ref().unwrap().pending.is_some());
                    s.status = "Новая команда".into();
                }
                39 => {
                    let Some(crate::pane_file::Preview::Board(other)) =
                        s.split.as_ref().unwrap().file.as_ref()
                    else {
                        panic!("missing shared Canvas")
                    };
                    if other.pending.is_some() {
                        return false;
                    }
                    let active = s.board.as_ref().unwrap();
                    for view in [active, other] {
                        assert!(view.error.is_none());
                        assert_eq!(view.data.nodes.len(), 1);
                        assert_eq!(view.previews["wharf"].text, "Верфь");
                    }
                    assert_eq!(s.status, "Новая команда");
                    assert_eq!(s.board_states()[0].pan, [-30., 10.]);
                    assert_eq!((active.zoom, other.zoom), (2., 1.));
                    assert_eq!(
                        s.recent_documents
                            .iter()
                            .filter(|p| p.as_str() == BOARD)
                            .count(),
                        1
                    );
                    s.action(Cmd::Split(true), w, cx);
                }
                40 => {
                    let Some(crate::pane_file::Preview::Board(branch)) =
                        s.grid.branches[0].1.file.as_ref()
                    else {
                        panic!("missing branch Canvas")
                    };
                    if branch.pending.is_some() {
                        return false;
                    }
                    assert_eq!(branch.data.nodes[0].id, "wharf");
                    s.apply_layout(Default::default(), w, cx);
                    fs::write(root.join("canvas-replacement").join(BOARD), "{").unwrap();
                    TREE_POINTS.with_borrow_mut(|p| p.remove(&188515));
                    s.action(Cmd::Open(BOARD.into()), w, cx);
                    s.board
                        .as_mut()
                        .unwrap()
                        .magnify(1.5, gpui::point(gpui::px(30.), gpui::px(-10.)));
                }
                41 => {
                    assert!(
                        s.board
                            .as_ref()
                            .unwrap()
                            .error
                            .as_ref()
                            .unwrap()
                            .contains(BOARD)
                    );
                    let file = root.join("canvas-replacement").join(BOARD);
                    assert_eq!(fs::read(&file).unwrap(), b"{");
                    let Some(pt) = TREE_POINTS.with_borrow(|p| p.get(&188515).copied()) else {
                        return false;
                    };
                    fs::write(file, DATA).unwrap();
                    w.on_next_frame(move |w, cx| live_click(pt, false, w, cx));
                }
                42 => {
                    let v = s.board.as_ref().unwrap();
                    assert!(v.error.is_none());
                    assert_eq!(v.zoom, 1.5);
                    assert_eq!(s.board_states()[0].pan, [-15., 5.]);
                    assert_eq!(s.boards.len(), 1);
                    assert_eq!(v.data.nodes.len(), 1);
                    s.action(Cmd::Close, w, cx);
                }
                43 => {
                    assert!(s.board.is_none());
                    assert_eq!(
                        fs::read(dir.join(BOARD)).unwrap(),
                        crate::board::limits::fixture().as_bytes()
                    );
                    assert_eq!(
                        fs::read(root.join("canvas-replacement").join(BOARD)).unwrap(),
                        DATA.as_bytes()
                    );
                    eprintln!(
                        "Canvas direct close, vault swap, restored split, branch and repair OK"
                    );
                }
                44 => {
                    let dir = root.join("rich-board");
                    fs::create_dir_all(dir.join("Холсты")).unwrap();
                    fs::create_dir_all(dir.join("Заметки")).unwrap();
                    for (name, body) in [
                        (MAP, RICH),
                        ("Маяк.svg", super::RESTART_SVG),
                        (ORIGIN, SOURCE),
                        ("Холсты/Цель.md", "Пирс"),
                        ("Заметки/Цель.md", "Маяк"),
                    ] {
                        fs::write(dir.join(name), body).unwrap()
                    }
                    s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
                    s.apply_layout(Default::default(), w, cx);
                    s.left = false;
                    s.right = false;
                    LINKS.with_borrow_mut(|m| m.clear());
                    s.action(Cmd::Open(MAP.into()), w, cx);
                }
                45 | 47 => {
                    let id = if self.0 == 45 {
                        "card-link"
                    } else {
                        "note-link"
                    };
                    let Some(pt) = LINKS.with_borrow(|m| {
                        let (l, i) = m.get(id)?;
                        l.position_for_index(*i)
                    }) else {
                        return false;
                    };
                    let view = s.board.as_ref().unwrap();
                    let line = &view.previews[id];
                    assert_eq!(line.spans.len(), 1);
                    assert_eq!(
                        line.text,
                        if self.0 == 45 {
                            "Корабль\n☑ Готово\n📍 На берег и [[Код]]"
                        } else {
                            "Раздел\nВетер К маяку"
                        }
                    );
                    assert!(line.formats.len() >= 2);
                    let pt = pt + gpui::point(gpui::px(4.), gpui::px(7.));
                    w.on_next_frame(move |w, cx| live_click(pt, false, w, cx));
                }
                46 | 48 => {
                    assert!(s.board.is_none(), "{}", s.status);
                    assert_eq!(
                        s.tabs[s.active].n.path,
                        if self.0 == 46 {
                            "Холсты/Цель.md"
                        } else {
                            "Заметки/Цель.md"
                        }
                    );
                    LINKS.with_borrow_mut(|m| m.clear());
                    s.action(Cmd::Open(MAP.into()), w, cx);
                }
                49 => {
                    let view = s.board.as_ref().unwrap();
                    let pos = view.bounds.get().origin + view.screen(&view.data.nodes[1]).center();
                    w.on_next_frame(move |w, cx| {
                        super::counted_click(
                            pos,
                            gpui::MouseButton::Left,
                            Default::default(),
                            2,
                            w,
                            cx,
                        )
                    });
                }
                50 => {
                    assert!(s.board.is_none(), "{}", s.status);
                    assert_eq!(s.tabs[s.active].n.path, ORIGIN);
                    for (path, raw) in [
                        (MAP, RICH),
                        ("Маяк.svg", super::RESTART_SVG),
                        (ORIGIN, SOURCE),
                        ("Холсты/Цель.md", "Пирс"),
                        ("Заметки/Цель.md", "Маяк"),
                    ] {
                        assert_eq!(
                            fs::read(root.join("rich-board").join(path)).unwrap(),
                            raw.as_bytes()
                        );
                    }
                    eprintln!(
                        "Canvas Markdown task, code, wiki and relative note link clicks, file fallback and bytes OK"
                    );
                }
                51 => {
                    s.action(Cmd::Open(MAP.into()), w, cx);
                }
                52 | 54 => {
                    assert!(s.zoom.is_none());
                    // The overlay must have left the hit-test tree before the next press.
                    if s.pictures.dimensions("Маяк.svg") != Some((100, 70)) {
                        return false;
                    }
                    let view = s.board.as_ref().unwrap();
                    assert_eq!(view.images.as_slice(), ["Маяк.svg"]);
                    let pt = view.bounds.get().origin
                        + view
                            .screen(&view.data.nodes[if self.0 == 52 { 2 } else { 3 }])
                            .center();
                    w.on_next_frame(move |w, cx| live_click(pt, false, w, cx));
                }
                53 | 55 => {
                    assert_eq!(s.zoom.as_deref(), Some("Маяк.svg"));
                    if s.pictures.dimensions("Маяк.svg") != Some((100, 70)) {
                        return false;
                    }
                    w.on_next_frame(|w, cx| {
                        super::scripted_key("escape", w, cx);
                    });
                }
                56 => {
                    assert!(s.zoom.is_none());
                    assert_eq!(s.board.as_ref().unwrap().path, MAP);
                    assert_eq!(
                        fs::read(root.join("rich-board").join("Маяк.svg")).unwrap(),
                        super::RESTART_SVG.as_bytes()
                    );
                    assert_eq!(
                        fs::read(root.join("rich-board").join(MAP)).unwrap(),
                        RICH.as_bytes()
                    );
                    eprintln!(
                        "Canvas local image embeds, one decoded SVG, two clicks and bytes OK"
                    );
                }
                _ => unreachable!(),
            }
            self.0 += 1;
            self.1 = 0;
            cx.notify();
            return false;
        }
        let case = self.0 / 3;
        let embedded = case >= 2;
        let stale = case.is_multiple_of(2);
        // Search panel, active query, secondary, third, secondary with board already open.
        let source = case / 2;
        let id = [197000, 188512, 188513, 188514, 188513][source];
        let dir = root.join(format!("canvas-click-{case}"));
        let board = dir.join(BOARD);
        let changed = if stale {
            DATA.replace("Верфь", "Гавань")
        } else {
            DATA.replace("100", "6700")
        };
        match self.0 % 3 {
            0 => {
                fs::create_dir(&dir).unwrap();
                fs::write(&board, DATA).unwrap();
                fs::write(dir.join(NOTE), BODY).unwrap();
                if source >= 2 {
                    fs::write(dir.join(EDIT), "Черновик").unwrap();
                }
                s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
                s.apply_layout(Default::default(), w, cx);
                s.edit_note(NOTE.into(), w, cx);
                if embedded {
                    s.action(Cmd::Read, w, cx);
                    if source >= 2 {
                        s.left = false;
                        s.right = false;
                        s.split_group(false, w, cx);
                        if source == 3 {
                            s.split_group(true, w, cx);
                        }
                        s.edit_note(EDIT.into(), w, cx);
                        if source == 4 {
                            s.action(Cmd::Open(BOARD.into()), w, cx);
                        }
                    }
                } else {
                    s.action(Cmd::SearchPane, w, cx);
                    s.q.update(cx, |q, cx| q.set_value(QUERY, w, cx));
                }
                TREE_POINTS.with_borrow_mut(|p| p.remove(&id));
            }
            1 => {
                let results = if source == 3 {
                    s.grid.branches[0].1.embeds.blocks.result(0)
                } else if source >= 2 {
                    s.split.as_ref().unwrap().embeds.blocks.result(0)
                } else if embedded {
                    s.embeds.blocks.result(0)
                } else {
                    s.results.as_ref()
                };
                let Some(results) = results else { return false };
                assert_eq!(results.files, 1, "{results:?}");
                assert_eq!(results.groups[0].path, BOARD);
                let Some(pt) = TREE_POINTS.with_borrow(|p| p.get(&id).copied()) else {
                    return false;
                };
                if source == 3 {
                    let scroll = &s.grid.branches[0].1.scroll;
                    if !scroll.bounds().contains(&pt) {
                        let mut offset = scroll.offset();
                        offset.y += scroll.bounds().center().y - pt.y;
                        scroll.set_offset(offset);
                        TREE_POINTS.with_borrow_mut(|p| p.remove(&id));
                        cx.notify();
                        return false;
                    }
                }
                if source == 4 {
                    assert_eq!(s.board.as_ref().unwrap().data.nodes[0].x, 100);
                } else if source >= 2 {
                    assert!(s.tabs[s.active].e.read(cx).focus_handle(cx).is_focused(w));
                }
                w.on_next_frame(move |w, cx| {
                    // Register the external write immediately before the queued mouse-up.
                    w.on_next_frame(move |_, _| fs::write(board, changed).unwrap());
                    live_click(pt, false, w, cx);
                });
            }
            _ => {
                assert_eq!(fs::read(&board).unwrap(), changed.as_bytes());
                assert_eq!(fs::read(dir.join(NOTE)).unwrap(), BODY.as_bytes());
                if source >= 2 {
                    assert_eq!(fs::read_to_string(dir.join(EDIT)).unwrap(), "Черновик");
                }
                if stale {
                    if source >= 2 {
                        assert_eq!(s.tabs[s.active].n.path, EDIT);
                        if source == 4 {
                            let view = s.board.as_ref().unwrap();
                            assert_eq!(view.data.nodes[0].x, 100);
                            assert!(view.marked.is_none() && s.view_focus.is_focused(w));
                        } else {
                            assert!(s.board.is_none() && s.boards.is_empty());
                            assert!(s.tabs[s.active].e.read(cx).focus_handle(cx).is_focused(w));
                        }
                    } else {
                        assert_eq!(s.tabs[s.active].n.path, NOTE);
                        if !embedded {
                            assert!(s.q.read(cx).focus_handle(cx).is_focused(w));
                        }
                        assert!(
                            s.board.is_none() && s.boards.is_empty() && s.preview() == embedded
                        );
                    }
                    assert!(
                        s.status.contains("повторите поиск"),
                        "case {case}: {}",
                        s.status
                    );
                } else {
                    let view = s
                        .board
                        .as_ref()
                        .unwrap_or_else(|| panic!("case {case}: {}", s.status));
                    assert_eq!(s.boards.len(), 1);
                    assert!(s.view_focus.is_focused(w));
                    assert_eq!(view.data.nodes[0].x, 6700);
                    assert_eq!(view.marked, Some(vault::CanvasMatch::Node("wharf".into())));
                }
                eprintln!("Canvas click OK embedded={embedded} stale={stale} source={source}");
            }
        }
        self.0 += 1;
        self.1 = 0;
        cx.notify();
        false
    }
}
