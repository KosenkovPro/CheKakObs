use super::{Cmd, Desk, TREE_POINTS, Window, group_preview::PAINT, image_preview::send};
use crate::{pdf, settings::Setting};
use gpui::Context;
use std::{cell::Cell, fs, path::Path, sync::Arc};

const NOTE: &str = "Ссылки.md";
const PDF: &str = "Атлас 1.pdf";
const BAD: &str = "Ошибка.pdf";
const DATA: &str = "\u{feff}Начало\r\n[[Атлас 1.pdf#page=2|вертикаль]]\r\n[альбом](Атлас%201.pdf#page=1)\r\n[[Атлас 1.pdf#page=3|лишняя]]\r\n[[Пропуск.pdf|пропуск]]\r\n";
const CORRUPT: &[u8] = b"%PDF-1.4\nbroken";
thread_local! {static OLD:Cell<Option<std::sync::Weak<()>>>=const{Cell::new(None)};}
fn checked(s: &Desk, w: &Window, expected: Result<u32, &str>) -> bool {
    let Some(result) = s.hover.as_ref().and_then(|h| h.result.as_ref()) else {
        return false;
    };
    match expected {
        Err(msg) => assert!(
            result.as_ref().is_err_and(|e| e.contains(msg)),
            "{:?}",
            result.as_ref().err()
        ),
        Ok(page) => {
            let content = result.as_ref().unwrap();
            assert_eq!(content.path, PDF);
            assert_eq!(content.text, format!("Стр. {page} из 2"));
            let (image, dims) = content.picture.as_ref().unwrap();
            let [width, height] = *dims;
            assert_eq!(*dims, if page == 1 { [660, 330] } else { [200, 400] });
            let mid = (((height / 2) * width + width / 2) * 4) as usize;
            let bgra = &image.as_bytes(0).unwrap()[mid..mid + 4];
            if page == 1 {
                assert!(bgra[2] > 240 && bgra[1] < 15)
            } else {
                assert!(bgra[1] > 240 && bgra[2] < 15)
            }
        }
    }
    let Some((id, inside)) = PAINT.take() else {
        return false;
    };
    assert!(inside);
    assert_eq!(id, w.window_handle().window_id());
    assert!(s.at_note(NOTE) && s.pdf.active.is_none() && s.pdf.tabs.is_empty());
    true
}

pub(super) fn step(
    i: usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let dir = root.join("pdf-preview");
    let tree = |path: &str, w: &mut Window| {
        let Some(index) = s.paths.iter().position(|p| p == path) else {
            return false;
        };
        let Some(pos) = TREE_POINTS.with_borrow(|p| p.get(&(100 + index)).copied()) else {
            return false;
        };
        send(pos, false, w);
        true
    };
    let link = |token: &str, w: &mut Window| {
        let t = &s.tabs[s.active];
        let e = t.e.read(cx);
        if !t.live.current_for_test(e) {
            return false;
        }
        let at = e.value().find(token).unwrap();
        let Some(bounds) = e.range_to_bounds(&(at..at + token.len())) else {
            return false;
        };
        if i == 8 || i == 11 {
            send(bounds.center(), true, w);
        } else {
            super::image_preview::send_link(bounds.center(), w);
        }
        true
    };
    match i {
        0 => {
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(NOTE), DATA).unwrap();
            fs::write(dir.join(PDF), pdf::sample()).unwrap();
            fs::write(dir.join(BAD), CORRUPT).unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = true;
            s.right = false;
            s.action(Cmd::Open(NOTE.into()), w, cx);
            if s.preview() {
                s.action(Cmd::Read, w, cx)
            }
            if !s.workspace.page_preview {
                s.change_setting(Setting::PagePreview, w, cx).unwrap()
            }
            if s.workspace.preview_ctrl {
                s.change_setting(Setting::PreviewCtrl, w, cx).unwrap()
            }
            TREE_POINTS.with_borrow_mut(|p| p.retain(|n, _| !(100..110).contains(n)));
        }
        1 => return tree(PDF, w),
        2 => {
            if !checked(s, w, Ok(1)) {
                return false;
            }
            return link("вертикаль", w);
        }
        3 => {
            if !checked(s, w, Ok(2)) {
                return false;
            }
            return link("альбом", w);
        }
        4 => {
            if !checked(s, w, Ok(1)) {
                return false;
            }
            return link("лишняя", w);
        }
        5 => {
            if !checked(s, w, Err("вне документа")) {
                return false;
            }
            return tree(BAD, w);
        }
        6 => {
            if !checked(s, w, Err("открыть PDF")) {
                return false;
            }
            return link("пропуск", w);
        }
        7 => {
            if !checked(s, w, Err("недоступен")) {
                return false;
            }
            return link("альбом", w);
        }
        8 => {
            OLD.set(Some(Arc::downgrade(&s.hover.as_ref().unwrap().generation)));
            return link("вертикаль", w);
        }
        9 => {
            if !checked(s, w, Ok(2)) {
                return false;
            }
            assert!(OLD.take().unwrap().upgrade().is_none());
            return tree(PDF, w);
        }
        10 => {
            assert!(s.hover.is_some());
            s.change_setting(Setting::PagePreview, w, cx).unwrap();
            assert!(s.hover.is_none());
        }
        11 => return link("вертикаль", w),
        12 => {
            assert!(s.hover.is_none());
            s.change_setting(Setting::PagePreview, w, cx).unwrap()
        }
        13 => {
            assert_eq!(fs::read(dir.join(PDF)).unwrap(), pdf::sample());
            assert_eq!(fs::read(dir.join(BAD)).unwrap(), CORRUPT);
            assert_eq!(fs::read_to_string(dir.join(NOTE)).unwrap(), DATA);
            eprintln!(
                "PDF preview tree, page links, invalid page, missing, corrupt, cancellation and bytes OK"
            )
        }
        _ => unreachable!(),
    }
    true
}
