use super::{Cmd, Desk, TREE_POINTS, Window, live_click};
use gpui::Context;
use std::{fs, path::Path};
use vault::bases::Presentation;
const FILE: &str = "Маршруты.base";
const NOTE: &str = "Планы.md";
pub(super) const DEF: &str = r#"filters: 'file.ext == "md"'
formulas:
  owner: this.file.name
views:
  - type: table
    name: Таблица
    order: [file.name,formula.owner]
  - type: list
    name: Рейсы
    order: [file.name]
  - type: cards
    name: Карточки
    order: [file.name]
  - type: table
    name: Будущее
    unknown: 12"#;
const MD: &str = "![[Маршруты.base#Рейсы]]\r\n~~~base\r\nviews:\r\n  - type: cards\r\n    name: Внутри\r\n    order: [file.name]\r\n~~~\r\n![[Маршруты.base#Будущее]]\r\n";
pub(super) fn step(
    i: usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let dir = root.join("inline-bases");
    const HOST: &str = "Отдел/Порт.md";
    const BODY: &str = "\u{feff}---\r\nПроект: Север\r\n---\r\nНа берегу\r\n";
    const INSERTED: &str = "Отдел/Заказы.base";
    const CREATED: &str = "Отдел/Дни.base";
    let click = |key, w: &mut Window| {
        let Some(pt) = TREE_POINTS.with_borrow(|p| p.get(&key).copied()) else {
            return false;
        };
        TREE_POINTS.with_borrow_mut(|p| p.retain(|id, _| !(189200..=189340).contains(id)));
        w.on_next_frame(move |w, cx| live_click(pt, false, w, cx));
        true
    };
    match i {
        0 => {
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(FILE), DEF).unwrap();
            fs::write(dir.join(NOTE), MD).unwrap();
            fs::write(dir.join("Яхта.md"), "Море").unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.action(Cmd::Open(NOTE.into()), w, cx);
            if !s.preview() {
                s.action(Cmd::Read, w, cx)
            }
        }
        1..=5 => {
            assert!(s.preview() && s.base.is_none());
            let blocks = s
                .page
                .iter()
                .enumerate()
                .filter(|(_, l)| l.base.is_some())
                .map(|(r, _)| s.embeds.bases.get(r).unwrap())
                .collect::<Vec<_>>();
            assert_eq!(blocks.len(), 3);
            if blocks.iter().any(|b| b.data.is_none()) {
                return false;
            }
            let doc = |n: usize| blocks[n].data.as_ref().unwrap().as_ref().unwrap();
            assert!(matches!(
                doc(1).table.as_ref().unwrap().presentation,
                Presentation::Cards { .. }
            ));
            assert!(doc(2).table.as_ref().unwrap_err().contains("unknown"));
            if i == 5 && (doc(2).source == DEF || doc(0).source == DEF) {
                s.poll_readers(cx);
                return false;
            }
            assert_eq!(
                doc(2).source,
                if i < 5 {
                    DEF.to_owned()
                } else {
                    DEF.replace("Таблица", "Обновлено")
                }
            );
            let t = doc(0).table.as_ref().unwrap();
            assert_eq!(t.rows.len(), 2);
            match i {
                1 => {
                    assert_eq!(blocks[0].index, 1);
                    assert!(matches!(t.presentation, Presentation::List { .. }));
                    return click(189200, w);
                }
                2 => {
                    assert_eq!(blocks[0].index, 0);
                    assert_eq!(t.rows[0].cells[1], NOTE);
                    return click(189202, w);
                }
                3 => {
                    assert_eq!(blocks[0].index, 2);
                    assert!(matches!(t.presentation, Presentation::Cards { .. }));
                    return click(189200, w);
                }
                4 => {
                    assert_eq!(blocks[0].index, 0);
                    assert_eq!(fs::read_to_string(dir.join(FILE)).unwrap(), DEF);
                    fs::write(dir.join(FILE), DEF.replace("Таблица", "Обновлено")).unwrap();
                    TREE_POINTS
                        .with_borrow_mut(|p| p.retain(|id, _| !(189200..=189340).contains(id)));
                    s.poll_readers(cx);
                }
                _ => {
                    assert_eq!(blocks[0].index, 1);
                    assert_eq!(doc(0).views[0], "Обновлено");
                    return click(189339, w);
                }
            }
        }
        6 => {
            if s.tabs[s.active].n.path != "Яхта.md" {
                return false;
            }
            assert_eq!(
                fs::read_to_string(dir.join(FILE)).unwrap(),
                DEF.replace("Таблица", "Обновлено")
            );
            assert_eq!(fs::read_to_string(dir.join(NOTE)).unwrap(), MD);
            eprintln!(
                "Inline Bases named list, table, cards, host formula, external refresh, source fallback and row navigation OK"
            )
        }
        7 => {
            fs::create_dir(dir.join("Отдел")).unwrap();
            fs::write(dir.join(HOST), BODY).unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.action(Cmd::Open(HOST.into()), w, cx);
        }
        8 => {
            if s.preview() {
                s.action(Cmd::Read, w, cx);
            }
            assert!(
                s.commands("Вставить новую базу")
                    .iter()
                    .any(|(_, c)| matches!(c, Cmd::InsertBase))
            );
            let t = &s.tabs[s.active];
            let end = t.n.text.trim_end().len();
            let start = t.n.text.find("На берегу").unwrap();
            t.e.update(cx, |e, cx| e.set_selected_range(start..end, cx));
            s.action(Cmd::InsertBase, w, cx)
        }
        9 | 12 | 14 => {
            let p = s.picker.as_ref().unwrap();
            if i != 14 {
                assert_eq!(p.input.read(cx).value().as_ref(), "Отдел/")
            }
            p.input.update(cx, |e, cx| {
                e.set_value(
                    if i == 14 {
                        CREATED
                    } else {
                        "Отдел/Заказы"
                    },
                    w,
                    cx,
                )
            });
            w.on_next_frame(|w, cx| super::scripted_key("enter", w, cx))
        }
        10 => {
            assert!(s.picker.is_none(), "{}", s.picker.as_ref().unwrap().error);
            assert!(s.v.is_base(INSERTED));
            assert_eq!(
                fs::read_to_string(dir.join(HOST)).unwrap(),
                format!("{BODY}![[Заказы.base]]\r\n")
            );
            w.on_next_frame(|w, cx| super::scripted_key("ctrl-z", w, cx))
        }
        11 => {
            assert!(s.sync(w, cx));
            assert_eq!(fs::read_to_string(dir.join(HOST)).unwrap(), BODY);
            assert!(s.v.base(INSERTED, 0, || false).unwrap().table.is_ok());
            assert!(
                s.commands("Создать базу")
                    .iter()
                    .any(|(_, c)| matches!(c, Cmd::NewBase))
            );
            s.action(Cmd::NewBase, w, cx)
        }
        13 => {
            assert!(!s.picker.as_ref().unwrap().error.is_empty());
            assert_eq!(fs::read_to_string(dir.join(HOST)).unwrap(), BODY);
        }
        15 => {
            let Some(v) = s.base.as_ref() else {
                return false;
            };
            let Some(data) = &v.data else { return false };
            assert_eq!(v.path, CREATED);
            assert!(data.as_ref().unwrap().table.is_ok());
            assert!(!s.enabled(&Cmd::InsertBase));
            assert_eq!(fs::read_to_string(dir.join(HOST)).unwrap(), BODY);
            eprintln!("Bases new and insert commands, conflict, selection, BOM CRLF and undo OK")
        }
        _ => unreachable!(),
    }
    true
}
