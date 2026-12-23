use super::{Cmd, Desk, TREE_POINTS, Window, live_click};
use gpui::Context;
use std::{fs, path::Path};

const CARD: &str = r##"{"nodes":[{"id":"base","type":"file","file":"Реестр.base","subpath":"#Порт","x":0,"y":0,"width":165,"height":65,"future":77}],"edges":[]}"##;
const PATH: &str = "Реестр.base";
const RAW: &str = "\u{feff}future: {key: 42}\r\nviews:\r\n  - type: table\r\n    name: 'Порт' # комментарий\r\n    order: [file.name]\r\n  - type: list\r\n    name: Список\r\n    order: [file.name]\r\n  - type: list\r\n    name: Архив\r\n    future: 77";

pub(super) fn step(
    i: usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let dir = root.join("base-rename");
    let file = dir.join(PATH);
    let click = |id, w: &mut Window| {
        let Some(pt) = TREE_POINTS.with_borrow(|p| p.get(&id).copied()) else {
            return false;
        };
        TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(145010..=145016).contains(id)));
        w.on_next_frame(move |w, cx| live_click(pt, false, w, cx));
        true
    };
    let ready = |s: &Desk| {
        let mut count = 0;
        for pane in s.split.iter().chain(s.grid.branches.iter().map(|(_, p)| p)) {
            let Some(crate::pane_file::Preview::Base(v)) = &pane.file else {
                panic!("missing Base preview")
            };
            let Some(doc) = &v.data else { return false };
            assert_eq!(
                doc.as_ref().unwrap().views[0],
                if i == 22 {
                    "Порт"
                } else {
                    "Новая: #1"
                }
            );
            count += 1;
        }
        assert_eq!(count, 2);
        let Some(doc) = &s.base.as_ref().unwrap().data else {
            return false;
        };
        assert_eq!(
            doc.as_ref().unwrap().views[0],
            if i == 22 {
                "Порт"
            } else {
                "Новая: #1"
            }
        );
        let p = s.base_states()[0].position.clone().unwrap();
        assert_eq!((p.sort, p.scroll), (Some((0, false)), [0, 85]));
        true
    };
    match i {
        0 => {
            fs::create_dir(&dir).unwrap();
            fs::write(&file, RAW).unwrap();
            fs::write(dir.join("A.md"), "Текст").unwrap();
            for n in 0..55 {
                fs::write(dir.join(format!("R{n}.md")), "Строка").unwrap();
            }
            fs::write(dir.join("R0.md"), "![[Реестр.base#Порт|Показать]]").unwrap();
            fs::write(dir.join("Виды.canvas"), CARD).unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            TREE_POINTS.with_borrow_mut(|p| p.remove(&145010));
            s.action(Cmd::Open(PATH.into()), w, cx);
        }
        1 | 3 | 11 => return click(145010, w),
        2 => {
            assert!(s.base.as_ref().unwrap().rename_input().is_some());
            w.on_next_frame(|w, cx| super::scripted_key("escape", w, cx));
        }
        4 | 12 => {
            let input = s.base.as_ref().unwrap().rename_input().unwrap().clone();
            input.update(cx, |q, cx| q.set_value("Новая: #1", w, cx));
            return click(145011, w);
        }
        5 | 13 => {
            let Some(count) = s.base.as_ref().unwrap().link_count() else {
                return false;
            };
            assert_eq!(count, 2);
            assert!(!TREE_POINTS.with_borrow(|p| p.contains_key(&145013)));
            return click(145012, w);
        }
        6 => {
            assert_eq!(fs::read(&file).unwrap(), RAW.as_bytes());
            fs::write(&file, format!("{RAW} ")).unwrap();
            return click(145013, w);
        }
        7 => {
            assert!(s.base.as_ref().unwrap().rename_conflict());
            assert_eq!(fs::read_to_string(&file).unwrap(), format!("{RAW} "));
            fs::write(&file, RAW).unwrap();
            return click(145014, w);
        }
        8 => return click(188520, w),
        9 => {
            assert_eq!(
                s.base_states()[0].position.as_ref().unwrap().sort,
                Some((0, false))
            );
            s.action(Cmd::Split(true), w, cx);
            s.action(Cmd::Split(true), w, cx);
            TREE_POINTS.with_borrow_mut(|p| p.remove(&145010));
        }
        10 => {
            s.base
                .as_ref()
                .unwrap()
                .scroll
                .set_offset(gpui::point(gpui::px(0.), gpui::px(-85.)));
        }
        14 => return click(145013, w),
        15 => {
            if !ready(s) {
                return false;
            }
            assert!(s.save_session(w, cx), "{:?}", s.layout_error);
            s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
        }
        16 => {
            if !ready(s) {
                return false;
            }
        }
        17 => {
            assert!(ready(s));
            eprintln!("Bases rename three groups, sort, scroll and session restore OK");
            let Some(data) = &s.base.as_ref().unwrap().data else {
                return false;
            };
            let doc = data.as_ref().unwrap();
            assert_eq!(doc.views, ["Новая: #1", "Список", "Архив"]);
            assert_eq!(
                fs::read_to_string(file).unwrap(),
                RAW.replace("'Порт'", "\"Новая: #1\"")
            );
            assert_eq!(fs::read_to_string(dir.join("A.md")).unwrap(), "Текст");
            eprintln!(
                "Bases rename review, cancellation, stale revision, BOM CRLF and extra fields OK"
            );
        }
        18 => return click(145010, w),
        19 => return click(145016, w),
        20 => return click(145012, w),
        21 => {
            assert_eq!(
                fs::read_to_string(file).unwrap(),
                RAW.replace("'Порт'", "\"Новая: #1\"")
            );
            return click(145013, w);
        }
        22 => {
            if !ready(s) {
                return false;
            }
            assert_eq!(
                fs::read_to_string(file).unwrap(),
                RAW.replace("'Порт'", "\"Порт\"")
            );
            eprintln!("Bases previous name reviewed and restored across groups OK");
        }
        23 => s.action(
            Cmd::Link("A.md".into(), "Реестр.base#Список|Все".into()),
            w,
            cx,
        ),
        24 => {
            let view = s.base.as_ref().unwrap();
            let Some(data) = &view.data else { return false };
            assert!(data.as_ref().unwrap().table.is_ok());
            assert_eq!(view.index, 1);
            assert_eq!(s.base_states()[0].view, 1);
            assert_eq!(
                fs::read_to_string(dir.join("R0.md")).unwrap(),
                "![[Реестр.base#Порт|Показать]]"
            );
            eprintln!("Bases dependent link scan, source bytes and named view navigation OK");
        }
        25 => s.action(Cmd::Open("Виды.canvas".into()), w, cx),
        26 => {
            let Some(view) = &s.board else { return false };
            let pos = view.bounds.get().origin + view.screen(&view.data.nodes[0]).center();
            w.on_next_frame(move |w, cx| live_click(pos, false, w, cx))
        }
        27 => {
            let Some(view) = s.base.as_ref() else {
                return false;
            };
            let Some(data) = &view.data else { return false };
            assert_eq!(view.index, 0);
            assert_eq!(data.as_ref().unwrap().views[view.index], "Порт");
            assert_eq!(fs::read_to_string(dir.join("Виды.canvas")).unwrap(), CARD);
            eprintln!("Canvas file card opens named Base view without rewriting JSON OK");
        }
        28 => s.action(Cmd::Link("A.md".into(), "Реестр.base#Архив".into()), w, cx),
        29 => {
            let view = s.base.as_ref().unwrap();
            let Some(data) = &view.data else { return false };
            let doc = data.as_ref().unwrap();
            assert_eq!(view.index, 2);
            assert!(doc.table.as_ref().err().unwrap().contains("future"));
            assert_eq!(doc.source, RAW.replace("'Порт'", "\"Порт\""));
            eprintln!("Bases named view with unsupported fields retains source OK");
        }
        _ => unreachable!(),
    }
    true
}
