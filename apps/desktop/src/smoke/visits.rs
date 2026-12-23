//! Same-file navigation uses distinct positions, even after reloading the layout.
use super::{Cmd, Desk, Window, scripted_key};
use gpui::{Context, point, px};
use std::{fs, path::Path};

const NOTE: &str = "Маршрут.md";
const OTHER: &str = "Переход.md";
const SAVED: &str = "Проверяем 🧭 историю";
pub(super) const TICKS: usize = 16;

fn verify_reader(s: &Desk, row: u32, clipped: f32) {
    assert!(s.preview());
    let scroll = &s.tabs[s.active].reading_scroll;
    let i = s
        .page
        .iter()
        .position(|l| l.depth == 0 && l.source_row == row)
        .unwrap();
    let y = scroll.bounds_for_item(i).unwrap().top() + scroll.offset().y - scroll.bounds().top();
    assert!(
        (y + px(clipped)).abs() <= px(1.),
        "reader row {row} at {y:?}, {}",
        s.status
    );
}

#[derive(Default)]
pub(super) struct Check(usize);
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
        let dir = root.join("visits");
        let text = (0..180)
            .map(|i| match i {
                0 => "Начало 🧭\n".to_string(),
                44 => "## Цель\n".into(),
                79 => "\n".into(),
                80 => "Фрагмент ^mark\n".into(),
                120 => "## Дальше\n".into(),
                _ => format!("Строка {i}\n"),
            })
            .collect::<String>();
        let raw = format!("\u{feff}{}", text.replace('\n', "\r\n"));
        let follow = |l: &str| Cmd::Link(NOTE.into(), l.into());
        let key = |key, w: &mut Window| w.on_next_frame(move |w, cx| scripted_key(key, w, cx));
        let cursor =
            |s: &Desk, cx: &Context<Desk>| s.tabs[s.active].e.read(cx).cursor_position().line;
        let selection = 0.."Начало 🧭".len();
        match self.0 {
            0 => {
                fs::create_dir(&dir).unwrap();
                fs::write(dir.join(NOTE), &raw).unwrap();
                fs::write(dir.join(OTHER), SAVED).unwrap();
                s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
                s.edit_note(NOTE.into(), w, cx);
                s.tabs[s.active].e.update(cx, |e, cx| {
                    e.set_selected_range_with_direction(selection, true, cx)
                });
            }
            1 => s.action(follow("#Цель|перейти"), w, cx),
            2 => {
                assert_eq!(cursor(s, cx), 44, "{}", s.status);
                s.action(follow("#^mark"), w, cx);
            }
            3 => {
                assert_eq!(cursor(s, cx), 80, "{}", s.status);
                key("alt-left", w);
            }
            4 => {
                assert_eq!(cursor(s, cx), 44, "{}", s.status);
                assert!(s.save_session(w, cx));
                let saved = s.v.layouts().unwrap().last.unwrap();
                assert!(matches!(saved.ahead.last(), Some(vault::Visit::At(_))));
                s.apply_layout(saved, w, cx);
                key("alt-left", w);
            }
            5 => {
                assert_eq!(
                    s.tabs[s.active].e.read(cx).selections()[0],
                    (selection, true)
                );
                key("alt-right", w);
            }
            6 => {
                assert_eq!(cursor(s, cx), 44);
                let counts = (s.back.len(), s.ahead.len());
                s.action(follow("#Отсутствует"), w, cx);
                assert_eq!((s.back.len(), s.ahead.len()), counts);
                assert!(!s.ahead.is_empty());
                s.action(follow("#Дальше"), w, cx);
                assert!(s.ahead.is_empty());
                assert_eq!(cursor(s, cx), 120);
                s.action(Cmd::Read, w, cx);
            }
            7 => {
                let scroll = &s.tabs[s.active].reading_scroll;
                let b = scroll.bounds_for_item(18).unwrap();
                scroll.set_offset(point(px(0.), scroll.bounds().top() - b.top() - px(7.)));
            }
            8 => {
                verify_reader(s, 18, 7.);
                s.action(follow("#^mark"), w, cx);
            }
            9 => {
                verify_reader(s, 80, 0.);
                s.action(Cmd::GoBack, w, cx);
            }
            10 => {
                verify_reader(s, 18, 7.);
                s.split_group(false, w, cx);
                s.switch_group(None, w, cx);
                assert!(s.back.is_empty() && s.ahead.is_empty());
                s.action(follow("#Дальше"), w, cx);
            }
            11 => {
                verify_reader(s, 120, 0.);
                assert_eq!(s.back.len(), 1);
                s.switch_group(None, w, cx);
                assert!(!s.ahead.is_empty());
                s.action(Cmd::GoForward, w, cx);
            }
            12 => {
                verify_reader(s, 80, 0.);
                assert_eq!(s.split.as_ref().unwrap().state.back.len(), 1);
                s.apply_layout(Default::default(), w, cx);
                s.edit_note(OTHER.into(), w, cx);
                s.tabs[s.active]
                    .e
                    .update(cx, |e, cx| e.set_selected_range(0..SAVED.len(), cx));
                s.navigate(NOTE.into(), w, cx);
            }
            13 => {
                let before = (s.back.clone(), s.ahead.clone());
                let temp = dir.join("moved.tmp");
                fs::rename(dir.join(OTHER), &temp).unwrap();
                s.action(Cmd::GoBack, w, cx);
                assert_eq!(s.tabs[s.active].n.path, NOTE);
                assert_eq!((s.back.clone(), s.ahead.clone()), before);
                fs::rename(&temp, dir.join(OTHER)).unwrap();
                s.action(Cmd::GoBack, w, cx);
                assert_eq!(s.tabs[s.active].n.path, OTHER);
                assert_eq!(s.tabs[s.active].e.read(cx).selected_value().as_ref(), SAVED);
                s.action(Cmd::GoForward, w, cx);
                assert_eq!(s.tabs[s.active].n.path, NOTE);
                s.open(OTHER.into(), w, cx);
                s.close_active(w, cx);
            }
            14 => {
                assert_eq!(s.tabs[s.active].n.path, NOTE);
                assert_eq!(s.back.last().unwrap().path(), OTHER);
                assert!(s.tabs.iter().all(|t| t.n.path != OTHER));
                let temp = dir.join("missing.tmp");
                fs::rename(dir.join(OTHER), &temp).unwrap();
                let before = (s.back.clone(), s.ahead.clone());
                s.action(Cmd::GoBack, w, cx);
                assert_eq!((s.back.clone(), s.ahead.clone()), before);
                assert_eq!(s.tabs[s.active].n.path, NOTE);
                fs::rename(temp, dir.join(OTHER)).unwrap();
                fs::write(dir.join(OTHER), "Иная версия").unwrap();
                s.action(Cmd::GoBack, w, cx);
                assert_eq!(s.tabs[s.active].n.path, OTHER);
                assert!(
                    s.status.contains("прежняя позиция пропущена"),
                    "{}",
                    s.status
                );
                assert!(s.tabs[s.active].e.read(cx).selected_range().is_empty());
            }
            15 => {
                assert_eq!(fs::read(dir.join(NOTE)).unwrap(), raw.as_bytes());
                assert_eq!(fs::read_to_string(dir.join(OTHER)).unwrap(), "Иная версия");
                eprintln!(
                    "Visit history heading, block, selection, reading, independent groups, restore, missing target and revision OK"
                );
            }
            _ => unreachable!(),
        }
        self.0 += 1;
        cx.notify();
        false
    }
}
