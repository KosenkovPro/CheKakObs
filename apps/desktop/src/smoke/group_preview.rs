use super::{Cmd, Desk, Window, scripted_key};
use crate::settings::Setting;
use gpui::{
    App, Bounds, Context, Modifiers, ModifiersChangedEvent, MouseMoveEvent, Pixels, PlatformInput,
    WindowId, px,
};
use std::{cell::Cell, fs, path::Path};

const NOTE: &str = "Ссылки.md";
const A: &str = "Остров.md";
const B: &str = "Маяк.md";
const SECTION: &str =
    "## Берег\n- [ ] **Свет** [[Остров|путь]]\n~~~rust\nlet a = 1;\n~~~\n> [!tip] Ветер\n> Здесь";
fn lighthouse() -> String {
    format!("\u{feff}---\nx: 1\n---\n# Север\nскрыто\n{SECTION}\n## Юг\nскрыто")
        .replace('\n', "\r\n")
}
const TEXT: &str = "\u{feff}Переходы\r\n[[Остров|первая]]\r\n[[Маяк#Берег|вторая]]\r\n";
thread_local! {
    static OLD:Cell<Option<std::sync::Arc<()>>>=const{Cell::new(None)};
    pub(super) static RECT:Cell<Option<Bounds<Pixels>>>=const{Cell::new(None)};
    pub(super) static PAINT:Cell<Option<(WindowId,bool)>>=const{Cell::new(None)};
}
struct Interrupted {
    window: gpui::AnyWindowHandle,
    position: gpui::Point<Pixels>,
    ctrl: bool,
    target: vault::PreviewTarget,
}
thread_local! {
    static LOST: Cell<Option<Interrupted>> = const { Cell::new(None) };
}
pub(crate) fn clear_interruption() {
    LOST.set(None)
}
pub(crate) fn interrupted(s: &Desk, w: &Window) {
    let h = s.hover.as_ref().unwrap();
    LOST.set(Some(Interrupted {
        window: w.window_handle(),
        position: h.position,
        ctrl: h.ctrl,
        target: h.target.clone(),
    }));
}
// A real focus change must cancel the card. Only repeat the interrupted
// synthetic gesture, without activating the window or resetting the deadline.
pub(super) fn resume(step: usize, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) -> bool {
    let Some(event) = LOST.take() else {
        return false;
    };
    if !matches!(step,387|388|391|394|396|401..=404|407..=411|416..=424) {
        return false;
    }
    assert!(s.hover.is_none());
    eprintln!(
        "Repeat synthetic hover after focus loss at {step} {:?}",
        event.target
    );
    PAINT.set(None);
    let mouse = MouseMoveEvent {
        position: event.position,
        pressed_button: None,
        modifiers: Modifiers {
            control: event.ctrl,
            ..Default::default()
        },
    };
    if (408..=411).contains(&step) {
        // The four corner checks use an explicit target, outside the file tree.
        s.hover_target(event.target, &mouse, cx);
    } else {
        let send = move |w: &mut Window, cx: &mut App| {
            if matches!(step, 387 | 396) {
                press(w, cx)
            } else {
                w.dispatch_event(PlatformInput::MouseMove(mouse), cx);
            }
        };
        if event.window.window_id() == w.window_handle().window_id() {
            w.on_next_frame(send)
        } else {
            event
                .window
                .update(cx, |_, other, cx| {
                    assert_eq!(other.display(cx).unwrap().id(), w.display(cx).unwrap().id());
                    other.on_next_frame(send)
                })
                .unwrap()
        }
    }
    true
}
pub(crate) fn painted(bounds: Bounds<Pixels>, w: &Window) {
    let size = w.viewport_size();
    let inside = bounds.size.width > px(100.)
        && bounds.size.height > px(20.)
        && bounds.left() >= px(0.)
        && bounds.top() >= px(0.)
        && bounds.right() <= size.width
        && bounds.bottom() <= size.height;
    RECT.set(Some(bounds));
    PAINT.set(Some((w.window_handle().window_id(), inside)));
}
fn press(w: &mut Window, cx: &mut App) {
    modifiers(true, w, cx)
}
fn release(w: &mut Window, cx: &mut App) {
    modifiers(false, w, cx)
}
fn modifiers(control: bool, w: &mut Window, cx: &mut App) {
    // GPUI dispatches a lone Ctrl release through the keystroke interceptor.
    let before = super::synthetic_input::SCRIPTED.replace(true);
    w.dispatch_event(
        PlatformInput::ModifiersChanged(ModifiersChangedEvent {
            modifiers: Modifiers {
                control,
                ..Default::default()
            },
            capslock: Default::default(),
        }),
        cx,
    );
    super::synthetic_input::SCRIPTED.set(before);
}
fn check(s: &Desk, path: &str, id: WindowId) -> bool {
    let Some(result) = s.hover.as_ref().and_then(|h| h.result.as_ref()) else {
        return false;
    };
    let result = result.as_ref().unwrap();
    assert_eq!(result.path, path);
    assert_eq!(result.text, if path == A { "Волны" } else { SECTION });
    if path == B {
        let lines = &result.lines;
        assert_eq!(lines[0].text, "Берег");
        assert_eq!(lines[0].heading_level, 2);
        assert_eq!(lines[1].text, "☐  Свет путь");
        assert_eq!(lines[1].spans.len(), 1);
        assert!(!lines[1].formats.is_empty());
        assert_eq!(lines[2].text, "let a = 1;");
        assert!(lines[2].code.is_some());
        assert!(lines[3].callout.is_some());
        assert_eq!(lines.len(), 5);
    }
    let Some((window, inside)) = PAINT.take() else {
        return false;
    };
    assert_eq!(window, id);
    assert!(inside);
    true
}
pub(super) fn step(
    i: usize,
    root: &Path,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let dir = root.join("group-preview");
    let file = dir.join(NOTE);
    let primary = w.window_handle().window_id();
    let hover = |token: &str, ctrl: bool, w: &mut Window, cx: &mut Context<Desk>| {
        let (e, live, child) = if i >= 9 {
            let t = s.tabs.iter().find(|t| t.n.path == NOTE).unwrap();
            let Some(h) = t.popout else { return false };
            (&t.e, &t.live, Some(h))
        } else {
            let p = if i >= 6 {
                &s.grid.branches[0].1
            } else {
                s.split.as_ref().unwrap()
            };
            (&p.mirror, &p.live, None)
        };
        let editor = e.read(cx);
        if !live.current_for_test(editor) {
            return false;
        }
        let at = editor.value().find(token).unwrap();
        let Some(bounds) = editor.range_to_bounds(&(at..at + token.len())) else {
            return false;
        };
        let position = bounds.center();
        PAINT.set(None);
        let send = move |w: &mut Window, cx: &mut App| {
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers: Modifiers {
                        control: ctrl,
                        ..Default::default()
                    },
                }),
                cx,
            );
        };
        if let Some(h) = child {
            let screen = w.display(cx).unwrap().id();
            h.update(cx, |_, other, cx| {
                assert_eq!(other.display(cx).unwrap().id(), screen);
                other.on_next_frame(send)
            })
            .unwrap()
        } else {
            w.on_next_frame(send)
        }
        true
    };
    match i {
        0 => {
            fs::create_dir(&dir).unwrap();
            fs::write(&file, TEXT).unwrap();
            fs::write(dir.join(A), "Волны").unwrap();
            fs::write(dir.join(B), lighthouse()).unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.left = false;
            s.right = false;
            if !s.workspace.page_preview {
                s.change_setting(Setting::PagePreview, w, cx).unwrap()
            }
            s.action(Cmd::Open(B.into()), w, cx);
            s.action(Cmd::NewTab, w, cx);
            s.action(Cmd::Open(NOTE.into()), w, cx);
            if s.preview() {
                s.action(Cmd::Read, w, cx)
            }
            s.action(Cmd::Split(false), w, cx);
            s.action(Cmd::Open(A.into()), w, cx);
        }
        1 => return hover("первая", false, w, cx),
        2 => {
            assert!(s.hover.is_none());
            w.on_next_frame(press)
        }
        3 => {
            OLD.set(Some(s.hover.as_ref().unwrap().generation.clone()));
            return hover("вторая", true, w, cx);
        }
        4 => {
            if !check(s, B, primary) {
                return false;
            }
            s.finish_hover(&OLD.take().unwrap(), Err("Запоздалый результат".into()), cx);
            assert_eq!(
                s.hover
                    .as_ref()
                    .unwrap()
                    .result
                    .as_ref()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .path,
                B
            );
            assert!(s.at_note(A));
            let editor = s.tabs.iter().find(|t| t.n.path == B).unwrap().e.clone();
            let saved = editor.read(cx).value().to_string();
            editor.update(cx, |e, cx| {
                e.set_value(
                    "## Берег
**Черновик**",
                    w,
                    cx,
                )
            });
            assert!(s.hover_card(None, w, cx).is_none());
            s.validate_hover(cx);
            assert!(s.hover.is_none());
            let target = vault::PreviewTarget::Link(NOTE.into(), "Маяк#Берег".into());
            let page =
                s.v.excerpt_page(&target, &s.reading_buffers("", cx))
                    .unwrap();
            assert_eq!(page.1[1].text, "Черновик");
            editor.update(cx, |e, cx| e.set_value(saved, w, cx));
            assert_eq!(fs::read_to_string(dir.join(B)).unwrap(), lighthouse());
            eprintln!("Markdown preview stale target rejected and draft read without saving OK");
            w.on_next_frame(release)
        }
        5 => {
            assert!(s.hover.is_none());
            s.action(Cmd::Open(NOTE.into()), w, cx);
            s.action(Cmd::Split(true), w, cx);
            s.action(Cmd::Open(B.into()), w, cx)
        }
        6 => return hover("первая", true, w, cx),
        7 => {
            if !check(s, A, primary) {
                return false;
            }
            assert!(s.at_note(B));
            s.change_setting(Setting::PagePreview, w, cx).unwrap();
            assert!(s.hover.is_none());
        }
        8 => {
            s.change_setting(Setting::PagePreview, w, cx).unwrap();
            s.action(Cmd::MergeGroups, w, cx);
            s.action(Cmd::Open(NOTE.into()), w, cx);
            s.action(Cmd::Popout, w, cx)
        }
        9 => return hover("вторая", true, w, cx),
        10 => {
            let h = s.popouts[0];
            if !check(s, B, h.window_id()) {
                return false;
            }
            assert!(s.hover_card(None, w, cx).is_none());
            h.update(cx, |_, other, _| other.on_next_frame(release))
                .unwrap()
        }
        11 => {
            assert!(s.hover.is_none());
            s.popouts[0]
                .update(cx, |_, other, _| other.on_next_frame(press))
                .unwrap()
        }
        12 => {
            let h = s.popouts[0];
            if !check(s, B, h.window_id()) {
                return false;
            }
            h.update(cx, |_, other, _| {
                other.on_next_frame(|w, cx| scripted_key("ctrl-shift-w", w, cx))
            })
            .unwrap();
        }
        13 => {
            if !s.popouts.is_empty() {
                return false;
            }
            assert!(s.hover.is_none());
        }
        14 => {
            assert_eq!(fs::read_to_string(&file).unwrap(), TEXT);
            assert_eq!(fs::read_to_string(dir.join(B)).unwrap(), lighthouse());
            eprintln!("Markdown preview heading, task, alias, code, callout and BOM CRLF OK");
            eprintln!(
                "Group preview secondary, branch, rapid change, Ctrl release, window bounds and close OK"
            )
        }
        _ => unreachable!(),
    }
    true
}
