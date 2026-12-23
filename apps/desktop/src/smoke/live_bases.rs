use super::{Cmd, Desk, TREE_POINTS, Window, live_click};
use gpui::{Context, PlatformInput, ScrollDelta, ScrollEvent, point, px};
use std::{fs, path::Path};
const FILE: &str = "Маршруты.base";
const NOTE: &str = "Планы.md";
const MD: &str = "![[Маршруты.base#Рейсы]]\r\n~~~base\r\nviews:\r\n  - type: cards\r\n    name: Внутри\r\n    order: [file.name]\r\n~~~\r\nФиниш";
pub(super) fn step(
    i: usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let dir = root.join("live-bases");
    let click = |key, w: &mut Window| {
        let Some(pt) = TREE_POINTS.with_borrow(|p| p.get(&key).copied()) else {
            return false;
        };
        TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(189200..189500).contains(id)));
        w.on_next_frame(move |w, cx| live_click(pt, false, w, cx));
        true
    };
    match i {
        0 => {
            fs::create_dir(&dir).unwrap();
            fs::write(
                dir.join(FILE),
                super::inline_bases::DEF
                    .replace("file.name]", "file.name,status]")
                    .replace("formula.owner]", "formula.owner,status]"),
            )
            .unwrap();
            fs::write(dir.join(NOTE), MD).unwrap();
            for n in 0..48 {
                fs::write(dir.join(format!("R{n:02}.md")), "Путь").unwrap()
            }
            fs::write(dir.join("Яхта.md"), "Море").unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.workspace.live = true;
            s.workspace.bases = true;
            s.action(Cmd::Open(NOTE.into()), w, cx);
            if s.preview() {
                s.action(Cmd::Read, w, cx)
            }
            TREE_POINTS.with_borrow_mut(|p| p.clear());
        }
        1 | 6 => {
            s.tabs[s.active].e.update(cx, |e, cx| {
                let end = e.text().len();
                e.set_selected_range(end..end, cx)
            });
        }
        2..=4 | 7 => {
            let Some(v) = s.embeds.bases.get(0) else {
                return false;
            };
            let Some(Ok(d)) = &v.data else { return false };
            if v.index != [0, 0, 1, 0, 2, 0, 0, 2][i] {
                return false;
            }
            assert!(d.table.is_ok());
            let Some(Ok(fence)) = s.embeds.bases.get(1).and_then(|v| v.data.as_ref()) else {
                return false;
            };
            assert_eq!(fence.views[0], "Внутри");
            if s.tabs[s.active].live.1.bases.borrow().len() != 2 {
                return false;
            }
            eprintln!("Live Bases step {i}, index {}", v.index);
            return click(
                match i {
                    2 => 189200,
                    3 => 189202,
                    4 => 189400,
                    _ => 189401,
                },
                w,
            );
        }
        5 | 8 => {
            let t = &s.tabs[s.active];
            let at = if i == 5 {
                0
            } else {
                MD.lines().next().unwrap().len() + 1
            };
            if t.e.read(cx).selected_range() != (at..at) {
                return false;
            }
            let bases = t.live.1.bases.borrow();
            if bases.len() != 1 {
                return false;
            }
            assert_eq!(bases[0].0, usize::from(i == 5));
            assert_eq!(t.e.read(cx).value().as_str(), MD.replace("\r\n", "\n"));
            assert_eq!(fs::read_to_string(dir.join(NOTE)).unwrap(), MD);
            if i == 8 {
                eprintln!("Live Bases views and source roundtrip OK")
            }
        }
        9 => {
            s.tabs[s.active].e.update(cx, |e, cx| {
                e.focus(w, cx);
                let end = e.text().len();
                e.set_selected_range(end..end, cx);
                e.replace(" · правка", w, cx);
            });
        }
        10 => {
            let Some(v) = s.embeds.bases.get(0) else {
                return false;
            };
            if s.tabs[s.active].live.1.bases.borrow().len() != 2 {
                return false;
            }
            assert_eq!(v.index, 2);
            TREE_POINTS.with_borrow_mut(|p| p.remove(&188520));
            return click(189200, w);
        }
        11 => {
            let Some(v) = s.embeds.bases.get(0) else {
                return false;
            };
            if v.data.is_none() || v.index != 0 {
                return false;
            }
            return click(188520, w);
        }
        12 => {
            let view = s.embeds.bases.get(0).unwrap();
            let bounds = view.scroll.bounds();
            assert!(view.scroll.max_offset().y > px(150.), "{bounds:?}");
            assert_eq!(view.scroll.offset().y, px(0.));
            let pos = bounds.center();
            w.on_next_frame(move |w, cx| {
                w.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position: pos,
                        delta: ScrollDelta::Pixels(point(px(0.), px(-125.))),
                        ..Default::default()
                    }),
                    cx,
                );
            });
        }
        13..=18 => {
            let row = usize::from(i >= 14);
            let Some(view) = s.embeds.bases.get(row) else {
                return false;
            };
            if !s.preview()
                && !s.tabs[s.active]
                    .live
                    .1
                    .bases
                    .borrow()
                    .iter()
                    .any(|b| b.0 == row)
            {
                return false;
            }
            let Some(Ok(doc)) = &view.data else {
                return false;
            };
            assert_eq!(view.index, 0, "step {i}");
            assert_eq!(doc.table.as_ref().unwrap().rows[0].cells[0], "R00");
            assert!(
                view.scroll.offset().y < px(-50.),
                "step {i}, {:?}",
                view.scroll.offset()
            );
            match i {
                13 => s.tabs[s.active].e.update(cx, |e, cx| {
                    e.set_selected_range(0..0, cx);
                    e.replace("Введение\n", w, cx);
                    e.set_selected_range(0..0, cx)
                }),
                14 => {
                    s.action(Cmd::Save, w, cx);
                    s.reload_page(cx)
                }
                15 | 16 => {
                    assert_eq!(s.preview(), i == 16);
                    s.action(Cmd::Read, w, cx)
                }
                17 => {
                    assert!(!s.preview());
                    assert_eq!(
                        fs::read_to_string(dir.join(NOTE)).unwrap(),
                        format!("Введение\r\n{MD} · правка")
                    );
                    s.poll_readers(cx)
                }
                _ => s.tabs[s.active].e.update(cx, |e, cx| {
                    let text = e.value();
                    let at = text.find("Рейсы").unwrap();
                    e.set_selected_range(at..at + "Рейсы".len(), cx);
                    e.replace("Карточки", w, cx);
                    e.set_selected_range(0..0, cx)
                }),
            }
        }
        19 => {
            let Some(view) = s.embeds.bases.get(1) else {
                return false;
            };
            if view.data.is_none() || view.index != 2 {
                return false;
            }
            assert_eq!(view.scroll.offset().y, px(0.));
            s.action(Cmd::Save, w, cx)
        }
        20 => {
            assert_eq!(
                fs::read_to_string(dir.join(NOTE)).unwrap(),
                format!("Введение\r\n{MD} · правка").replace("Рейсы", "Карточки")
            );
            eprintln!("Live Bases edit, scroll, reading mode and target replacement OK")
        }
        21 => {
            s.action(Cmd::Open(FILE.into()), w, cx);
            s.action(Cmd::Popout, w, cx)
        }
        22 => {
            if !s.files_out.contains_key(FILE) {
                return false;
            }
            super::file_tabs::check_window(s, FILE, w, cx);
            s.action(Cmd::Open(NOTE.into()), w, cx);
            if s.preview() {
                s.action(Cmd::Read, w, cx)
            }
            s.tabs[s.active]
                .e
                .update(cx, |e, cx| e.set_selected_range(0..0, cx));
        }
        23..=25 => {
            let link = &s.files_out[FILE];
            let Some(child) = link.view.read(cx).base.as_ref() else {
                return false;
            };
            let Some(host) = s.embeds.bases.get(1) else {
                return false;
            };
            let mut ready = true;
            for (v, idx) in [(host, 2), (child, 0)] {
                let Some(Ok(doc)) = &v.data else { return false };
                assert_eq!(v.index, idx);
                let table = doc.table.as_ref().unwrap();
                let row = table.rows.iter().find(|r| r.path == "R00.md").unwrap();
                assert_eq!(row.cells.len(), if idx == 0 { 3 } else { 2 });
                let value = row.cells.last().unwrap();
                if i == 23 {
                    assert_ne!(value, "готово")
                }
                if i == 24 && value != "готово" || i == 25 && value != "проверено" {
                    ready = false
                }
            }
            if !ready {
                s.poll_readers(cx);
                return false;
            }
            if i == 25 {
                super::file_tabs::check_window(s, FILE, w, cx);
                link.window
                    .update(cx, |_, other, cx| {
                        link.view
                            .update(cx, |child, cx| child.action(Cmd::Popout, other, cx));
                    })
                    .unwrap();
            } else {
                let status = if i == 23 {
                    "готово"
                } else {
                    "проверено"
                };
                fs::write(
                    dir.join("R00.md"),
                    format!("---\nstatus: {status}\n---\nПуть"),
                )
                .unwrap();
                s.poll_readers(cx);
            }
        }
        26 => {
            if !s.files_out.is_empty() {
                return false;
            }
            assert_eq!(
                fs::read_to_string(dir.join(NOTE)).unwrap(),
                format!("Введение\r\n{MD} · правка").replace("Рейсы", "Карточки")
            );
            assert_eq!(
                fs::read_to_string(dir.join("R00.md")).unwrap(),
                "---\nstatus: проверено\n---\nПуть"
            );
            eprintln!("Live Bases detached and embedded row refresh OK")
        }
        _ => unreachable!(),
    }
    true
}
