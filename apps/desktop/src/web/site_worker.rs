//! Dedicated main thread and native event loop for one offline edition.
//! No vault argument, server, temporary HTML file or script bridge.
use crate::publish::PdfSettings;
use std::io::{self, Read, Write};
use tao::{
    dpi::{PhysicalPosition, PhysicalSize},
    event::{ElementState, Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    keyboard::{KeyCode, ModifiersState},
    window::WindowBuilder,
};
use vault::publish::{EDITION_LIMIT, EDITION_PREFIX};
use wry::{NewWindowResponse, PageLoadEvent, WebViewBuilder};
mod pdf;

pub(super) const PRINT: u8 = b'P';
pub(super) const FOCUS: u8 = b'F';
pub(super) const FIND: u8 = b'G';
pub(super) const RETURN_TO_READER: u8 = b'C';
pub(super) const SELECT: u8 = b'T';
pub(super) const SELECTION_LIMIT: usize = 12_000_000;
// Inspect the rendered, inert document and its selection in one turn.
// Keep [] distinct from an empty selection so an excessive clip never
// becomes a request to save the entire document.
const FIND_SCRIPT: &str = concat!(include_str!("reader_snapshot.js"), "(true, null)");

pub(super) fn reader_script(find: bool) -> &'static str {
    if find { FIND_SCRIPT } else { SELECTION_SCRIPT }
}

const SELECTION_SCRIPT: &str = concat!(
    "(selection => selection.length ? (",
    include_str!("reader_snapshot.js"),
    ")(false, () => selection) : [])(",
    include_str!("reader_selection.js"),
    "(true))"
);
pub(super) const READY: u8 = b'R';
pub(super) const PRINT_RETURNED: u8 = b'D';
pub(super) const PRINT_ERROR: u8 = b'E';
pub(super) const NO_SCREEN: u8 = b'S';
const CLOSE: u8 = b'X';
const ZOOM: std::ops::RangeInclusive<u8> = 128..=198;

pub(super) fn zoom_command(percent: u16) -> u8 {
    128 + (percent.clamp(80, 150) - 80) as u8
}

fn reply(value: u8) {
    let mut pipe = io::stdout().lock();
    let _ = pipe.write_all(&[value]).and_then(|_| pipe.flush());
}

// Only the app's fixed reader query may return text. Keep the tag,
// length and payload together even if navigation fires at the same time.
fn send_selection(json: &str) {
    let bytes = if json.len() <= SELECTION_LIMIT {
        json.as_bytes()
    } else {
        b"[]"
    };
    let mut pipe = io::stdout().lock();
    let _ = pipe
        .write_all(&[SELECT])
        .and_then(|_| pipe.write_all(&(bytes.len() as u32).to_le_bytes()))
        .and_then(|_| pipe.write_all(bytes))
        .and_then(|_| pipe.flush());
}

fn read_edition(page: bool) -> Option<String> {
    let mut length = [0u8; 4];
    let mut input = io::stdin().lock();
    input.read_exact(&mut length).ok()?;
    let size = u32::from_le_bytes(length) as usize;
    let (prefix, limit) = if page {
        (vault::web::snapshot::PREFIX, vault::web::snapshot::LIMIT)
    } else {
        (EDITION_PREFIX, EDITION_LIMIT)
    };
    if !(prefix.len()..=limit).contains(&size) {
        return None;
    }
    let mut data = vec![0; size];
    input.read_exact(&mut data).ok()?;
    let html = String::from_utf8(data).ok()?;
    (html.starts_with(prefix) && !html.contains('\0')).then_some(html)
}

pub(crate) enum Mode {
    Edition,
    Pdf,
    Page,
}

pub(crate) fn run(mode: Mode) -> std::process::ExitCode {
    use std::process::ExitCode;
    let export = matches!(mode, Mode::Pdf);
    let page = matches!(mode, Mode::Page);
    let settings = if export {
        let mut bytes = [0; 5];
        if io::stdin().read_exact(&mut bytes).is_err() {
            return ExitCode::FAILURE;
        }
        let Some(settings) = PdfSettings::decode(bytes) else {
            return ExitCode::FAILURE;
        };
        Some(settings)
    } else {
        None
    };
    let mut caption = String::new();
    if page {
        let mut size = [0; 2];
        if io::stdin().read_exact(&mut size).is_err() {
            return ExitCode::FAILURE;
        }
        let size = u16::from_le_bytes(size) as usize;
        if !(1..=8192).contains(&size)
            || io::stdin()
                .take(size as u64)
                .read_to_string(&mut caption)
                .is_err()
            || caption.len() != size
            || caption != vault::web::snapshot::origin(&caption)
        {
            return ExitCode::FAILURE;
        }
        caption.push_str("  |  CheKakObs Web");
    }
    let Some(html) = read_edition(page) else {
        return ExitCode::FAILURE;
    };
    let events = EventLoopBuilder::<u8>::with_user_event().build();
    let mut builder = WindowBuilder::new()
        .with_visible(false)
        .with_title(if page {
            &caption
        } else {
            "CheKakObs · Предпросмотр и печать"
        })
        .with_inner_size(tao::dpi::LogicalSize::new(970., 740.));
    if !export && std::env::var_os("CK_SECOND").is_some() {
        #[cfg(target_os = "linux")]
        {
            use tao::platform::unix::EventLoopWindowTargetExtUnix;
            if events.is_wayland() {
                reply(NO_SCREEN);
                return ExitCode::FAILURE;
            }
        }
        let Some(primary) = events.primary_monitor() else {
            reply(NO_SCREEN);
            return ExitCode::FAILURE;
        };
        let Some(monitor) = events.available_monitors().find(|m| *m != primary) else {
            reply(NO_SCREEN);
            return ExitCode::FAILURE;
        };
        let size = monitor.size();
        let pos = monitor.position();
        let width = (size.width * 4 / 5).max(1);
        let height = (size.height * 4 / 5).max(1);
        builder = builder
            .with_inner_size(PhysicalSize::new(width, height))
            .with_position(PhysicalPosition::new(
                pos.x + ((size.width - width) / 2) as i32,
                pos.y + ((size.height - height) / 2) as i32,
            ));
    }
    let Ok(window) = builder.build(&events) else {
        return ExitCode::FAILURE;
    };
    let loaded = events.create_proxy();
    let browser = WebViewBuilder::new()
        .with_incognito(true)
        .with_devtools(false)
        .with_javascript_disabled()
        .with_navigation_handler(move |url| {
            if page
                && let Some(index) = url
                    .strip_prefix(vault::web::snapshot::NAV)
                    .and_then(|n| n.parse::<u16>().ok())
                    .filter(|n| *n < 4096)
            {
                let mut pipe = io::stdout().lock();
                let _ = pipe
                    .write_all(&[b'L', index as u8, (index >> 8) as u8])
                    .and_then(|_| pipe.flush());
                return false;
            }
            url == "about:blank" || url.starts_with("about:blank#") || url.starts_with('#')
        })
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_drag_drop_handler(|_| true)
        .with_on_page_load_handler(move |event, _| {
            if matches!(event, PageLoadEvent::Finished) {
                let _ = loaded.send_event(READY);
            }
        })
        .with_html(html);
    #[cfg(target_os = "linux")]
    let result = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let Some(host) = window.default_vbox() else {
            return ExitCode::FAILURE;
        };
        browser.build_gtk(host)
    };
    #[cfg(target_os = "macos")]
    let result = browser.build(&window);
    let Ok(view) = result else {
        return ExitCode::FAILURE;
    };
    #[cfg(target_os = "linux")]
    if page {
        use webkit2gtk::{SettingsExt, WebViewExt};
        use wry::WebViewExtUnix;
        // Match the embedded, CSP-restricted snapshot. Never enable markup
        // scripts or a bridge from site content to the owner.
        if let Some(settings) = WebViewExt::settings(&view.webview()) {
            settings.set_enable_javascript_markup(false);
            settings.set_enable_javascript(true);
        }
    }
    if !export {
        let commands = events.create_proxy();
        std::thread::spawn(move || {
            let mut input = io::stdin().lock();
            let mut cmd = [0; 1];
            while input.read_exact(&mut cmd).is_ok()
                && (matches!(cmd[0], PRINT | FOCUS)
                    || ZOOM.contains(&cmd[0])
                    || (page && matches!(cmd[0], SELECT | FIND)))
            {
                if commands.send_event(cmd[0]).is_err() {
                    return;
                }
            }
            let _ = commands.send_event(CLOSE);
        });
    }
    let mut ready = false;
    let mut modifiers = ModifiersState::empty();
    window.set_visible(!export);
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } if page && ready => reply(RETURN_TO_READER),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            }
            | Event::UserEvent(CLOSE) => *flow = ControlFlow::Exit,
            Event::WindowEvent {
                event: WindowEvent::ModifiersChanged(current),
                ..
            } => modifiers = current,
            Event::WindowEvent {
                event: WindowEvent::Focused(false),
                ..
            } => modifiers = ModifiersState::empty(),
            Event::WindowEvent {
                event:
                    WindowEvent::KeyboardInput {
                        event,
                        is_synthetic: false,
                        ..
                    },
                ..
            } if event.state == ElementState::Pressed && !event.repeat => {
                let shortcut = if cfg!(target_os = "macos") {
                    ModifiersState::SUPER
                } else {
                    ModifiersState::CONTROL
                };
                match event.physical_key {
                    KeyCode::Escape if modifiers.is_empty() => *flow = ControlFlow::Exit,
                    KeyCode::KeyW if page && ready && modifiers == shortcut => {
                        reply(RETURN_TO_READER)
                    }
                    KeyCode::KeyW if modifiers == shortcut => *flow = ControlFlow::Exit,
                    // The owner rechecks the reviewed edition before accepting a request.
                    KeyCode::KeyR if page && ready && modifiers == shortcut => reply(b'U'),
                    KeyCode::KeyF if page && ready && modifiers == shortcut => reply(FIND),
                    KeyCode::ArrowLeft if page && ready && modifiers == ModifiersState::ALT => {
                        reply(b'B')
                    }
                    KeyCode::ArrowRight if page && ready && modifiers == ModifiersState::ALT => {
                        reply(b'A')
                    }
                    KeyCode::KeyP if !page && ready && modifiers == shortcut => reply(PRINT),
                    _ => {}
                }
            }
            Event::UserEvent(READY) if !ready => {
                ready = true;
                if let Some(settings) = settings {
                    if pdf::write(&view, settings).is_err() {
                        std::process::exit(1);
                    }
                    *flow = ControlFlow::Exit;
                    return;
                }
                reply(READY);
            }
            Event::UserEvent(command @ (SELECT | FIND)) if page && ready => {
                if view
                    .evaluate_script_with_callback(reader_script(command == FIND), |json| {
                        send_selection(&json)
                    })
                    .is_err()
                {
                    send_selection("null");
                }
            }
            Event::UserEvent(FOCUS) => {
                window.set_minimized(false);
                window.set_focus();
            }
            Event::UserEvent(code) if ZOOM.contains(&code) => {
                let _ = view.zoom(f64::from(code - 128 + 80) / 100.);
            }
            Event::UserEvent(PRINT) if !page && ready => {
                window.set_minimized(false);
                window.set_focus();
                reply(if view.print().is_ok() {
                    PRINT_RETURNED
                } else {
                    PRINT_ERROR
                });
            }
            _ => {}
        }
    })
}
