//! Same editor and undo history throughout, independent selection in the second group.
use super::{Desk, EntityInputHandler, Window, session::route_key};
use gpui::Context;
use std::{fs, path::Path};

const NAME: &str = "Сессия.md";
const MARK: &str = "ориентир 🧭";

fn body(i: usize) -> String {
    format!(
        "---\nid: 007 # keep\n---\n# Правка {i}{}\nСохраняем {MARK} здесь\nКонец {i}\n",
        "Я".repeat(i % 7)
    )
}
fn encoded(text: &str) -> String {
    format!("\u{feff}{}", text.replace('\n', "\r\n"))
}
pub(super) struct Check {
    tick: usize,
    cycles: usize,
    start: Option<std::time::Instant>,
}
impl Check {
    pub fn new() -> Self {
        let cycles = std::env::var("CK_EDIT_CYCLES").map_or(1, |s| s.parse::<usize>().unwrap());
        assert!((1..=2000).contains(&cycles));
        Self {
            tick: 0,
            cycles,
            start: None,
        }
    }
    pub fn ticks(&self) -> usize {
        1 + 4 * self.cycles
    }
    pub fn step(
        &mut self,
        root: &Path,
        s: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        if self.tick == self.ticks() {
            return true;
        }
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        let dir = root.join("edit-session");
        let file = dir.join(NAME);
        if self.tick == 0 {
            self.start = Some(std::time::Instant::now());
            fs::create_dir(&dir).unwrap();
            let text = body(0);
            fs::write(file, encoded(&text)).unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.edit_note(NAME.into(), w, cx);
            let at = text.find(MARK).unwrap();
            s.tabs[s.active].e.update(cx, |e, cx| {
                e.set_selected_range_with_direction(at..at + MARK.len(), true, cx)
            });
            s.split_group(false, w, cx);
            s.focus_document(w, cx);
        } else {
            let cycle = (self.tick - 1) / 4;
            let phase = (self.tick - 1) % 4;
            let value = body(cycle + usize::from(phase % 2 == 1));
            let editor = s.tabs[s.active].e.clone();
            assert_eq!(
                editor.read(cx).value().as_ref(),
                value,
                "cycle {cycle}, phase {phase}"
            );
            assert!(s.sync(w, cx), "{}", s.status);
            assert_eq!(fs::read(&file).unwrap(), encoded(&value).as_bytes());
            let start = value.find(MARK).unwrap();
            let selection = (start..start + MARK.len(), true);
            s.sync_mirror(w, cx);
            let pane = s.split.as_ref().unwrap();
            assert_eq!(
                pane.mirror.read(cx).selections()[0],
                selection,
                "cycle {cycle}, phase {phase}"
            );
            match phase {
                0 => {
                    let next = body(cycle + 1);
                    editor.update(cx, |e, cx| {
                        e.set_selected_range(0..value.len(), cx);
                        e.replace_text_in_range(None, &next, w, cx);
                    });
                }
                1 | 2 => {
                    let key = if phase == 1 { "ctrl-z" } else { "ctrl-y" };
                    w.on_next_frame(move |w, cx| route_key(key, w, cx));
                }
                _ => {
                    let cursor = editor.read(cx).selections();
                    s.switch_group(None, w, cx);
                    assert!(s.split.as_ref().unwrap().state.second_active);
                    assert_eq!(editor.read(cx).selections()[0], selection);
                    assert_eq!(editor.read(cx).selected_value().as_ref(), MARK);
                    s.switch_group(None, w, cx);
                    assert_eq!(s.tabs[s.active].e, editor);
                    assert_eq!(editor.read(cx).selections(), cursor);
                    assert!(s.save_session(w, cx), "{}", s.status);
                    let saved = s.v.layouts().unwrap().last.unwrap();
                    let other = &saved.split.as_ref().unwrap().other[0];
                    assert_eq!(other.selections, [(start, start + MARK.len(), true)]);
                    assert_eq!(other.revision, s.tabs[s.active].n.rev);
                    if cycle + 1 == self.cycles {
                        s.apply_layout(saved, w, cx);
                        assert_eq!(
                            s.split.as_ref().unwrap().mirror.read(cx).selections()[0],
                            selection
                        );
                        assert_eq!(s.tabs[s.active].e.read(cx).selections(), cursor);
                        assert_eq!(fs::read(file).unwrap(), encoded(&value).as_bytes());
                        eprintln!(
                            "Same note edit, undo, redo, switch, restore, selection and bytes OK cycles={} elapsed_ms={}",
                            self.cycles,
                            self.start.unwrap().elapsed().as_millis()
                        );
                    }
                }
            }
        }
        self.tick += 1;
        cx.notify();
        false
    }
}
