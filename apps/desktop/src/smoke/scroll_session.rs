//! Verify actual painted rows, including a view hidden while the source changes.
use super::{Desk, Window};
use gpui::{Context, point, px};
use std::{fs, path::Path};

const NOTE: &str = "Прокрутка.md";
const OTHER: &str = "Вкладка.md";
const TOP: usize = 80;
pub(super) const TICKS: usize = 9;

#[derive(Default)]
pub(super) struct Check {
    tick: usize,
    y: f32,
}

impl Check {
    pub fn step(
        &mut self,
        root: &Path,
        s: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        if self.tick == TICKS {
            return true;
        }
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        let dir = root.join("scroll-session");
        let text = (0..180)
            .map(|i| format!("Строка {i} 🧭\n"))
            .collect::<String>();
        let prefix = format!(
            "{}\n{}",
            "Длинная вставка ".repeat(24),
            "Новая строка\n".repeat(10)
        );
        let added = prefix.lines().count();
        let at = text.find("Строка 80 ").unwrap();
        let raw = |value: &str| format!("\u{feff}{}", value.replace('\n', "\r\n"));
        if self.tick == 0 {
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(NOTE), raw(&text)).unwrap();
            fs::write(dir.join(OTHER), "Без правок").unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.left = false;
            s.right = false;
            s.edit_note(NOTE.into(), w, cx);
            s.split_group(false, w, cx);
        } else {
            let active = s.tabs[s.active].e.clone();
            let mirror = s.split.as_ref().unwrap().mirror.clone();
            let position = |editor: &super::super::EditorState, row: usize, offset: usize| {
                let top = editor.viewport_anchor().expect("expected scrolled text");
                assert_eq!(
                    top.0,
                    offset,
                    "phase {}, top {top:?}, y {}",
                    self.tick,
                    editor.scroll_y_f64()
                );
                let b = editor
                    .row_bounds(row + 3)
                    .expect("reference row not visible");
                f32::from(b.top() - editor.input_bounds().top())
            };
            let verify = |y: f32| {
                assert!(
                    (y - self.y).abs() <= 1.0,
                    "phase {} row moved from {} to {}",
                    self.tick,
                    self.y,
                    y
                )
            };
            match self.tick {
                1 => {
                    let h = f32::from(mirror.read(cx).line_height().unwrap());
                    let started = std::time::Instant::now();
                    mirror.update(cx, |e, cx| {
                        e.set_scroll_offset(point(px(0.), px(-h * TOP as f32 - 5.)), cx)
                    });
                    let dispatch = started.elapsed().as_micros();
                    w.on_next_frame(move |_, _| {
                        println!("p1_scroll,{dispatch},{}", started.elapsed().as_micros());
                    });
                    w.refresh();
                }
                2 => {
                    self.y = position(mirror.read(cx), TOP, at);
                    assert_eq!(active.read(cx).scroll_y_f64(), 0.);
                    active.update(cx, |e, cx| e.set_value(format!("{prefix}{text}"), w, cx));
                    assert!(s.sync(w, cx));
                    s.sync_mirror(w, cx);
                }
                3 => {
                    let e = mirror.read(cx);
                    assert!(
                        e.display_map()
                            .offset_to_display_row(at + prefix.len(), false)
                            > TOP + added
                    );
                    verify(position(e, TOP + added, at + prefix.len()));
                    assert_eq!(active.read(cx).scroll_y_f64(), 0.);
                    assert_eq!(
                        fs::read(dir.join(NOTE)).unwrap(),
                        raw(&format!("{prefix}{text}")).as_bytes()
                    );
                    s.switch_group(None, w, cx);
                }
                4 => {
                    verify(position(active.read(cx), TOP + added, at + prefix.len()));
                    assert_eq!(mirror.read(cx).scroll_y_f64(), 0.);
                    s.open(OTHER.into(), w, cx);
                    s.switch_group(None, w, cx);
                }
                5 => {
                    assert_eq!(s.split.as_ref().unwrap().state.selected, OTHER);
                    assert_eq!(s.tabs[s.active].n.path, NOTE);
                    active.update(cx, |e, cx| e.set_value(text.clone(), w, cx));
                    assert!(s.save_session(w, cx));
                    let saved = s.v.layouts().unwrap().last.unwrap();
                    let view = saved
                        .split
                        .as_ref()
                        .unwrap()
                        .other
                        .iter()
                        .find(|v| v.path == NOTE)
                        .unwrap();
                    assert_eq!(view.scroll_anchor.unwrap().0, at);
                    s.apply_layout(saved, w, cx);
                }
                6 => s.switch_group(Some(NOTE.into()), w, cx),
                7 => {
                    verify(position(active.read(cx), TOP, at));
                    assert_eq!(mirror.read(cx).scroll_y_f64(), 0.);
                    assert!(s.save_session(w, cx));
                    s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
                }
                8 => {
                    verify(position(active.read(cx), TOP, at));
                    assert_eq!(mirror.read(cx).scroll_y_f64(), 0.);
                    assert_eq!(fs::read(dir.join(NOTE)).unwrap(), raw(&text).as_bytes());
                    assert_eq!(fs::read_to_string(dir.join(OTHER)).unwrap(), "Без правок");
                    eprintln!(
                        "Viewport anchored after wrapped insertion, group change, hidden deletion and layout restore OK row_y={}",
                        self.y
                    );
                }
                _ => unreachable!(),
            }
        }
        self.tick += 1;
        cx.notify();
        false
    }
}
