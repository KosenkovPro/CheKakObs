use super::{Cmd, Desk, Window};
use crate::PaneTarget;
use gpui::{Context, ScrollHandle, point, px};
use std::{fs, path::Path};

const NOTE: &str = "Чтение.md";
const OTHER: &str = "Другая.md";
const TARGET: &str = "Абзац 80 🧭";
pub(super) const TICKS: usize = 10;

fn index(lines: &[vault::ReadingLine]) -> usize {
    lines
        .iter()
        .position(|l| l.depth == 0 && l.text == TARGET)
        .unwrap()
}
fn verify(lines: &[vault::ReadingLine], scroll: &ScrollHandle, tick: usize) {
    let dy = scroll.bounds_for_item(index(lines)).unwrap().top() + scroll.offset().y
        - scroll.bounds().top();
    assert!(
        (dy + px(5.)).abs() <= px(1.),
        "reader phase {tick} target {dy:?} top {:?} offset {:?}",
        scroll.logical_scroll_top(),
        scroll.offset()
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
        let dir = root.join("reader-scroll");
        let text = format!(
            "> [!note]+ Важно\n> Сворачиваемый текст\n\n{}",
            (0..150)
                .map(|i| format!("Абзац {i} 🧭\n"))
                .collect::<String>()
        );
        let start = format!("{}\n![[Вложение]]\n", "Длинное начало ".repeat(42));
        let child = "Текст из вложения\n".repeat(12);
        let raw = |txt: &str| format!("\u{feff}{}", txt.replace('\n', "\r\n"));
        match self.0 {
            0 => {
                fs::create_dir(&dir).unwrap();
                fs::write(dir.join(NOTE), raw(&text)).unwrap();
                fs::write(dir.join(OTHER), "Без правок").unwrap();
                fs::write(dir.join("Вложение.md"), &child).unwrap();
                s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
                s.left = false;
                s.right = false;
                s.edit_note(NOTE.into(), w, cx);
                s.action(Cmd::Read, w, cx);
                s.split_group(false, w, cx);
                s.action(Cmd::Read, w, cx);
                assert!(!s.preview() && s.split.as_ref().unwrap().state.reading);
            }
            1 => s.fold_callout(0, PaneTarget::Secondary, false, cx),
            2 => {
                let p = s.split.as_ref().unwrap();
                assert_eq!(p.scroll.bounds_for_item(1).unwrap().size.height, px(0.));
                let b = p.scroll.bounds_for_item(index(&p.page)).unwrap();
                p.scroll
                    .set_offset(point(px(0.), p.scroll.bounds().top() - b.top() - px(5.)));
            }
            3 => {
                let p = s.split.as_ref().unwrap();
                verify(&p.page, &p.scroll, self.0);
                s.tabs[s.active]
                    .e
                    .update(cx, |e, cx| e.set_value(format!("{start}{text}"), w, cx));
                assert!(s.sync(w, cx));
            }
            4 => {
                let p = s.split.as_ref().unwrap();
                let header = p.page.iter().position(|l| l.callout.is_some()).unwrap();
                assert!(p.page.iter().filter(|l| l.depth > 0).count() >= 12);
                assert!(
                    p.scroll.bounds_for_item(0).unwrap().size.height
                        > p.scroll
                            .bounds_for_item(index(&p.page))
                            .unwrap()
                            .size
                            .height
                );
                assert_eq!(
                    p.scroll.bounds_for_item(header + 1).unwrap().size.height,
                    px(0.)
                );
                verify(&p.page, &p.scroll, self.0);
                assert_eq!(s.tabs[s.active].e.read(cx).scroll_y_f64(), 0.);
                s.switch_group(None, w, cx);
            }
            5 => {
                assert!(s.preview());
                verify(&s.page, &s.tabs[s.active].reading_scroll, self.0);
                s.open(OTHER.into(), w, cx);
                s.switch_group(None, w, cx);
            }
            6 => {
                assert!(!s.preview());
                assert_eq!(s.split.as_ref().unwrap().state.selected, OTHER);
                s.tabs[s.active]
                    .e
                    .update(cx, |e, cx| e.set_value(text.clone(), w, cx));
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
                assert_eq!(view.reading_anchor, Some((text.find(TARGET).unwrap(), 5)));
                s.apply_layout(saved, w, cx);
            }
            7 => s.switch_group(Some(NOTE.into()), w, cx),
            8 => {
                assert!(s.preview());
                verify(&s.page, &s.tabs[s.active].reading_scroll, self.0);
                assert!(s.save_session(w, cx));
                s.apply_layout(s.v.layouts().unwrap().last.unwrap(), w, cx);
            }
            9 => {
                verify(&s.page, &s.tabs[s.active].reading_scroll, self.0);
                assert_eq!(s.split.as_ref().unwrap().mirror.read(cx).scroll_y_f64(), 0.);
                assert_eq!(fs::read(dir.join(NOTE)).unwrap(), raw(&text).as_bytes());
                assert_eq!(fs::read_to_string(dir.join(OTHER)).unwrap(), "Без правок");
                assert_eq!(fs::read_to_string(dir.join("Вложение.md")).unwrap(), child);
                eprintln!(
                    "Reading viewport wrapped insert, folded callout, embed, hidden removal, switch, restore and bytes OK"
                );
            }
            _ => unreachable!(),
        }
        self.0 += 1;
        cx.notify();
        false
    }
}
