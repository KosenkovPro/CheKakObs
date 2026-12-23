//! Synthetic soft break editing in a large Live Preview note.
use super::{Desk, Window, scripted_key};
use gpui::{Context, EntityInputHandler, Pixels, Size, px, size};
use std::{fmt::Write as _, fs, ops::Range, path::Path};
pub(super) const TICKS: usize = 13;
const NAME: &str = "Маршрут.md";
const HEADER: &str = "---\ntitle: Маршрут\naliases: [Поездка, Отчёт]\n---\n\n# План поездки\n\n";
const INSERT: &str = "Новый 🧭 маршрут е\u{301} через реку\nВторая строка ";
fn body() -> String {
    let mut text = HEADER.to_string();
    text.push_str("Сверить **план** с [[Карта#Север|картой района]] и проверить тропу[^1]. ");
    text.push_str(&"Собрать рюкзак и проверить снаряжение перед подъёмом. ".repeat(9));
    text.push_str("Вернуться до заката.\n\n> [!note]- Справка\n> Запасной маршрут остаётся закрытым.\n\n| Пункт | Время |\n| --- | --- |\n| Мост | 10:00 |\n| Склон | 12:30 |\n\n- [ ] Выбрать трек #поход\n\n[^1]: Свериться с картой.\n\n");
    for i in 1..=630 {
        if i % 15 == 1 {
            writeln!(text, "\n## Дневник, участок {i}\n").unwrap();
        }
        let topic = [
            "ручей",
            "склон",
            "брод",
            "перевал",
            "ущелье",
            "сосновый лес",
            "источник",
        ][i % 7];
        writeln!(
            text,
            "{i}. На участке {topic} встретились две группы и сверили свой план с расписанием."
        )
        .unwrap();
        if i % 30 == 0 {
            text.push_str("\n- [x] Сверили **координаты** и [[Карта]]\n\n");
        }
    }
    assert!(text.len() > 65536);
    text
}
fn encoded(text: &str) -> String {
    format!("\u{feff}{}", text.replace('\n', "\r\n"))
}
#[derive(Default)]
pub(super) struct Check {
    original: String,
    edited: String,
    viewport: Size<Pixels>,
    font: u8,
    selection: Range<usize>,
    wide: Vec<usize>,
    narrow: Vec<usize>,
}
fn offsets(e: &crate::EditorState) -> Vec<usize> {
    let map = e.display_map();
    let line = HEADER.lines().count();
    map.buffer_line_to_display_row_range(line)
        .unwrap()
        .map(|row| {
            let at = map.display_row_column_to_offset(row, 0);
            assert!(e.text().is_char_boundary(at));
            assert_eq!(map.offset_to_display_row(at, false), row);
            at
        })
        .collect()
}
impl Check {
    pub fn step(
        &mut self,
        step: usize,
        root: &Path,
        s: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        let dir = root.join("live-wrap-edit");
        let file = dir.join(NAME);
        if step == 0 {
            self.viewport = w.viewport_size();
            self.font = s.appearance.font;
            self.original = body();
            fs::create_dir(&dir).unwrap();
            fs::write(&file, encoded(&self.original)).unwrap();
            fs::write(dir.join("Карта.md"), "# Север\n").unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            s.workspace.wrap = true;
            s.workspace.live = true;
            s.appearance.font = 16;
            s.edit_note(NAME.into(), w, cx);
            let at = HEADER.len() + "Сверить ".len();
            s.tabs[s.active]
                .e
                .update(cx, |e, cx| e.set_selected_range(at..at, cx));
            return true;
        }
        let tab = &s.tabs[s.active];
        let editor = tab.e.clone();
        let e = editor.read(cx);
        if !tab.live.current_for_test(e) {
            cx.notify();
            return false;
        }
        let source = if matches!(step, 5 | 7) {
            &self.edited
        } else {
            &self.original
        };
        assert_eq!(e.value().len(), source.len(), "step {step}");
        assert!(e.value().as_ref() == source);
        let hidden = source[..source.find("> Запасной").unwrap()].lines().count();
        assert!(
            e.display_map().is_buffer_line_hidden(hidden),
            "callout step {step}"
        );
        match step {
            1 => {
                self.wide = offsets(e);
                assert!(self.wide.len() >= 4);
                self.selection = self.wide[1]..self.wide[3];
                editor.update(cx, |e, cx| {
                    e.set_selected_range_with_direction(self.selection.clone(), true, cx)
                });
            }
            2 => {
                assert_eq!(e.selections()[0], (self.selection.clone(), true));
                assert_eq!(offsets(e), self.wide);
                w.resize(size(px(590.), self.viewport.height));
            }
            3 => {
                if w.viewport_size().width >= self.viewport.width {
                    return false;
                }
                assert_eq!(e.selections()[0], (self.selection.clone(), true));
                self.narrow = offsets(e);
                assert!(self.narrow.len() > self.wide.len());
                self.selection = self.narrow[1]..self.narrow[2];
                editor.update(cx, |e, cx| {
                    e.set_selected_range_with_direction(self.selection.clone(), true, cx)
                });
            }
            4 => {
                assert_eq!(e.selections()[0], (self.selection.clone(), true));
                assert_eq!(offsets(e), self.narrow);
                self.edited = self.original.clone();
                self.edited.replace_range(self.selection.clone(), INSERT);
                editor.update(cx, |e, cx| e.replace_text_in_range(None, INSERT, w, cx));
            }
            5 | 7 => {
                let at = self.selection.start + INSERT.len();
                assert_eq!(e.selected_range(), at..at);
                assert!(s.sync(w, cx), "{}", s.status);
                assert!(fs::read_to_string(&file).unwrap() == encoded(&self.edited));
                w.on_next_frame(|w, cx| scripted_key("ctrl-z", w, cx));
            }
            6 | 8 => {
                assert_eq!(e.selections()[0], (self.selection.clone(), true));
                assert_eq!(offsets(e), self.narrow);
                assert!(s.sync(w, cx), "{}", s.status);
                assert!(fs::read_to_string(&file).unwrap() == encoded(&self.original));
                if step == 6 {
                    w.on_next_frame(|w, cx| scripted_key("ctrl-y", w, cx));
                } else {
                    s.appearance.font = 21;
                }
            }
            9 => {
                assert_eq!(e.selections()[0], (self.selection.clone(), true));
                assert!(offsets(e).len() > self.narrow.len());
                s.appearance.font = 16;
                w.resize(self.viewport);
            }
            10 => {
                if w.viewport_size().width < self.viewport.width - px(1.) {
                    return false;
                }
                assert_eq!(offsets(e), self.wide);
                assert_eq!(e.selections()[0], (self.selection.clone(), true));
                let at = self.original.find("| Мост").unwrap() + "| ".len();
                let end = self.original.find("12:30").unwrap() + 5;
                self.selection = at..end;
                editor.update(cx, |e, cx| {
                    e.set_selected_range_with_direction(self.selection.clone(), true, cx)
                });
            }
            11 => {
                assert_eq!(e.selections()[0], (self.selection.clone(), true));
                assert_eq!(tab.live.dimensions(e), Some((2, 2)));
                let at = self.original.find("[^1]:").unwrap();
                editor.update(cx, |e, cx| e.set_selected_range(at..at, cx));
            }
            12 => {
                assert_eq!(tab.live.dimensions(e), None);
                assert!(s.sync(w, cx), "{}", s.status);
                assert!(fs::read_to_string(&file).unwrap() == encoded(&self.original));
                assert_eq!(
                    fs::read_to_string(dir.join("Карта.md")).unwrap(),
                    "# Север\n"
                );
                s.appearance.font = self.font;
                eprintln!(
                    "Live soft break edit OK, bytes={}, wide={}, narrow={}, scale={}, undo redo, reversed selection, callout, table, footnote, YAML and BOM CRLF",
                    self.original.len(),
                    self.wide.len(),
                    self.narrow.len(),
                    w.scale_factor()
                );
            }
            _ => unreachable!(),
        }
        true
    }
}
