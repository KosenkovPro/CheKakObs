use super::{Cmd, Desk, TREE_POINTS, Window, live_click};
use gpui::Context;
use std::{fs, path::Path};
const BASE: &str = "Парк.base";
const HOST: &str = "Рейсы.md";
const DEF: &str = r#"views:
  - type: list
    name: Все
  - type: table
    name: Парк
    filters: 'status == "да"'
    order: [file.name, цена]"#;
const YES: &str = "---\nstatus: да\nцена: 7\n---\n";
const NO: &str = "---\nstatus: нет\nцена: 0\n---\n";
const BODY: &str = "![[Парк.base#Парк]]\n~~~base\nfilters: 'file.hasTag(\"рейс\")'\nviews:\n  - type: list\n    name: Метки\n    order: [file.name]\n~~~";
pub(super) fn step(
    i: usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let dir = root.join("base-rows");
    let note = |n: usize| dir.join(format!("R{n:03}.md"));
    let click = |key, w: &mut Window| {
        let Some(pt) = TREE_POINTS.with_borrow_mut(|p| p.remove(&key)) else {
            return false;
        };
        w.on_next_frame(move |w, cx| live_click(pt, false, w, cx));
        true
    };
    match i {
        0 => {
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(BASE), DEF).unwrap();
            fs::write(dir.join(HOST), BODY).unwrap();
            for n in 0..84 {
                fs::write(note(n), if n < 83 { YES } else { NO }).unwrap()
            }
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            TREE_POINTS.with_borrow_mut(|p| {
                p.remove(&188520);
                p.remove(&188521);
            });
            s.show_base(BASE.into(), Some(1), w, cx)
        }
        1..=6 => {
            let v = s.base.as_ref().unwrap();
            let Some(data) = &v.data else { return false };
            let table = data.as_ref().unwrap().table.as_ref().unwrap();
            assert_eq!(v.index, 1);
            let pos = s.base_states()[0].position.clone();
            match i {
                1 => {
                    assert_eq!(table.rows.len(), 83);
                    return click(188520, w);
                }
                2 => {
                    assert_eq!(pos.unwrap().sort, Some((0, false)));
                    return click(188520, w);
                }
                3 => {
                    assert_eq!(pos.unwrap().sort, Some((0, true)));
                    return click(188521, w);
                }
                4 => {
                    assert_eq!(pos.unwrap().page, 1);
                    fs::write(note(83), YES.replace("7", "12")).unwrap();
                    s.poll_readers(cx)
                }
                5 => {
                    if table.rows.len() != 84 {
                        s.poll_readers(cx);
                        return false;
                    }
                    let pos = pos.unwrap();
                    assert_eq!((pos.sort, pos.page), (Some((0, true)), 1));
                    assert_eq!(table.rows[0].cells, ["R083", "12"]);
                    for n in 0..5 {
                        fs::write(note(n), NO).unwrap()
                    }
                    s.poll_readers(cx)
                }
                _ => {
                    if table.rows.len() != 79 {
                        s.poll_readers(cx);
                        return false;
                    }
                    let pos = pos.unwrap();
                    assert_eq!((pos.sort, pos.page), (Some((0, true)), 0));
                    assert_eq!(table.rows[78].path, "R005.md");
                    s.action(Cmd::Open(HOST.into()), w, cx)
                }
            }
        }
        7 => {
            if !s.preview() {
                s.action(Cmd::Read, w, cx)
            }
        }
        8..=10 => {
            assert!(s.preview() && s.base.is_none());
            let Some(first) = s.embeds.bases.get(0).and_then(|v| v.data.as_ref()) else {
                return false;
            };
            let Some(second) = s.embeds.bases.get(1).and_then(|v| v.data.as_ref()) else {
                return false;
            };
            let a = &first.as_ref().unwrap().table.as_ref().unwrap().rows;
            let b = &second.as_ref().unwrap().table.as_ref().unwrap().rows;
            if i == 8 {
                assert_eq!(a.len(), 79);
                assert!(b.is_empty());
                fs::write(note(0), format!("{YES}#рейс")).unwrap();
                s.poll_readers(cx)
            } else if i == 9 {
                if a.len() != 80 || b.len() != 1 {
                    s.poll_readers(cx);
                    return false;
                }
                assert_eq!(a[0].path, "R000.md");
                assert_eq!(b[0].path, "R000.md");
                fs::write(note(0), NO).unwrap();
                s.poll_readers(cx)
            } else {
                if a.len() != 79 || !b.is_empty() {
                    s.poll_readers(cx);
                    return false;
                }
                assert_eq!(fs::read_to_string(dir.join(BASE)).unwrap(), DEF);
                assert_eq!(fs::read_to_string(dir.join(HOST)).unwrap(), BODY);
                eprintln!(
                    "Bases live rows, filter entry and exit, sort, page clamp, embedded file and tag block OK"
                )
            }
        }
        11 => {
            TREE_POINTS.with_borrow_mut(|p| {
                p.remove(&189200);
            });
        }
        12 => return click(189200, w),
        13..=15 => {
            let Some(v) = s.embeds.bases.get(0) else {
                return false;
            };
            let Some(data) = &v.data else { return false };
            assert_eq!(v.index, 0);
            let rows = &data.as_ref().unwrap().table.as_ref().unwrap().rows;
            if rows.iter().any(|r| r.path == "R099.md") != (i == 14) {
                s.poll_readers(cx);
                return false;
            }
            if i == 15 {
                assert_eq!(fs::read_to_string(dir.join(HOST)).unwrap(), BODY);
                eprintln!("Bases embedded selection survives tree additions and removals OK")
            } else {
                if i == 13 {
                    fs::write(note(99), YES).unwrap()
                } else {
                    fs::remove_file(note(99)).unwrap()
                }
                s.v = s.v.rescan(&[HOST.into()]).unwrap().unwrap().into();
                s.reload_page(cx);
                s.poll_readers(cx)
            }
        }
        _ => unreachable!(),
    }
    true
}
