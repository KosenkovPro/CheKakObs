use super::{Cmd, Desk, TREE_POINTS, Window, group_preview::PAINT};
use crate::settings::Setting;
use gpui::{Context, Modifiers, MouseMoveEvent, Pixels, PlatformInput, Point, point, px};
use std::{fs, path::Path};

const NOTE: &str = "Галерея.md";
const SVG: &str = "Порт#1.svg";
const PNG: &str = "Бухта.png";
const BAD: &str = "Битый.png";
const TEXT: &str = "\u{feff}Начало\r\n[порт](Порт%231.svg)\r\n[[Бухта.png|бухта]]\r\n";
const DRAW: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="2400" height="800"><rect width="2400" height="800" fill="red"/></svg>"#;

fn event(position: Point<Pixels>, control: bool) -> MouseMoveEvent {
    MouseMoveEvent {
        position,
        pressed_button: None,
        modifiers: Modifiers {
            control,
            ..Default::default()
        },
    }
}
pub(super) fn send(position: Point<Pixels>, ctrl: bool, w: &mut Window) {
    PAINT.set(None);
    w.on_next_frame(move |w, cx| {
        w.dispatch_event(PlatformInput::MouseMove(event(position, ctrl)), cx);
    });
}
pub(super) fn send_link(position: Point<Pixels>, w: &mut Window) {
    // Close an overlapping card and refresh the hit-test tree before hovering.
    w.on_next_frame(move |w, cx| {
        super::scripted_key("escape", w, cx);
        send(position, true, w);
    });
}
fn checked(s: &Desk, path: &str, w: &Window) -> bool {
    let Some(result) = s.hover.as_ref().and_then(|h| h.result.as_ref()) else {
        return false;
    };
    if path == BAD {
        assert!(result.as_ref().is_err_and(|e| e.contains("изображение")));
    } else {
        let data = result.as_ref().unwrap();
        assert_eq!(data.path, path);
        let (image, dims) = data.picture.as_ref().unwrap();
        let pixels = image.as_bytes(0).unwrap();
        if path == SVG {
            assert_eq!(dims, &[2400, 800]);
            assert_eq!(pixels.len(), 660 * 220 * 4);
            assert_eq!(&pixels[..4], &[0, 0, 255, 255]);
        } else {
            assert_eq!(dims, &[500, 1000]);
            assert_eq!(pixels.len(), 200 * 400 * 4);
            assert_eq!(&pixels[..4], &[255, 0, 0, 255]);
        }
    }
    let Some((id, inside)) = PAINT.take() else {
        return false;
    };
    assert!(inside);
    assert_eq!(id, w.window_handle().window_id());
    assert!(s.at_note(NOTE) && s.zoom.is_none());
    true
}
pub(super) fn step(
    i: usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let dir = root.join("image-preview");
    let tree = |path: &str, ctrl: bool, w: &mut Window| {
        let Some(index) = s.paths.iter().position(|p| p == path) else {
            return false;
        };
        let Some(pos) = TREE_POINTS.with_borrow(|p| p.get(&(100 + index)).copied()) else {
            return false;
        };
        send(pos, ctrl, w);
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
        send_link(bounds.center(), w);
        true
    };
    match i {
        0 => {
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(NOTE), TEXT).unwrap();
            fs::write(dir.join(SVG), DRAW).unwrap();
            fs::write(dir.join(BAD), "broken").unwrap();
            image::RgbaImage::from_pixel(500, 1000, image::Rgba([0, 0, 255, 255]))
                .save(dir.join(PNG))
                .unwrap();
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
        1 => return tree(SVG, false, w),
        2 => {
            if !checked(s, SVG, w) {
                return false;
            }
            return link("бухта", w);
        }
        3 => {
            if !checked(s, PNG, w) {
                return false;
            }
            return link("порт", w);
        }
        4 => {
            if !checked(s, SVG, w) {
                return false;
            }
            return tree(BAD, false, w);
        }
        5 => {
            if !checked(s, BAD, w) {
                return false;
            }
            s.change_setting(Setting::PreviewCtrl, w, cx).unwrap()
        }
        6 => return tree(PNG, false, w),
        7 => {
            assert!(s.hover.is_none());
            return tree(PNG, true, w);
        }
        8 => {
            if !checked(s, PNG, w) {
                return false;
            }
            s.change_setting(Setting::PreviewCtrl, w, cx).unwrap();
            let size = w.viewport_size();
            PAINT.set(None);
            s.hover_target(
                vault::PreviewTarget::File(SVG.into(), None),
                &event(point(size.width - px(1.), size.height - px(1.)), false),
                cx,
            );
        }
        9..=12 => {
            if !checked(s, SVG, w) {
                return false;
            }
            let bounds = super::group_preview::RECT.take().unwrap();
            assert!(!bounds.contains(&s.hover.as_ref().unwrap().position));
            if i < 12 {
                let size = w.viewport_size();
                let x = if i == 10 { size.width - px(1.) } else { px(1.) };
                let y = if i == 11 {
                    size.height - px(1.)
                } else {
                    px(1.)
                };
                s.hover_target(
                    vault::PreviewTarget::File(SVG.into(), None),
                    &event(point(x, y), false),
                    cx,
                );
                return true;
            }
            s.change_setting(Setting::PagePreview, w, cx).unwrap();
            assert!(s.hover.is_none());
        }
        13 => return tree(SVG, true, w),
        14 => {
            assert!(s.hover.is_none());
            s.change_setting(Setting::PagePreview, w, cx).unwrap();
            assert_eq!(fs::read_to_string(dir.join(NOTE)).unwrap(), TEXT);
            assert_eq!(fs::read_to_string(dir.join(SVG)).unwrap(), DRAW);
            eprintln!("Image preview tree, PNG, SVG, links, malformed, Ctrl and four corners OK")
        }
        _ => unreachable!(),
    }
    true
}
