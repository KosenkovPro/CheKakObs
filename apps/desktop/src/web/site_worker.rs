//! Dedicated main thread and native event loop for one offline edition.
//! No vault argument, server, temporary HTML file or script bridge.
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

pub(super) const PRINT: u8 = b'P';
pub(super) const FOCUS: u8 = b'F';
pub(super) const READY: u8 = b'R';
pub(super) const PRINT_RETURNED: u8 = b'D';
pub(super) const PRINT_ERROR: u8 = b'E';
pub(super) const NO_SCREEN: u8 = b'S';
const CLOSE: u8 = b'X';

fn reply(value: u8) {
    let mut pipe = io::stdout().lock();
    let _ = pipe.write_all(&[value]).and_then(|_| pipe.flush());
}

fn read_edition() -> Option<String> {
    let mut length = [0u8; 4];
    let mut input = io::stdin().lock();
    input.read_exact(&mut length).ok()?;
    let size = u32::from_le_bytes(length) as usize;
    if !(EDITION_PREFIX.len()..=EDITION_LIMIT).contains(&size) {
        return None;
    }
    let mut data = vec![0; size];
    input.read_exact(&mut data).ok()?;
    let html = String::from_utf8(data).ok()?;
    (html.starts_with(EDITION_PREFIX) && !html.contains('\0')).then_some(html)
}

pub(crate) fn run() -> std::process::ExitCode {
    use std::process::ExitCode;
    let Some(html) = read_edition() else {
        return ExitCode::FAILURE;
    };
    let events = EventLoopBuilder::<u8>::with_user_event().build();
    let mut builder = WindowBuilder::new()
        .with_visible(false)
        .with_title("CheKakObs · Предпросмотр и печать")
        .with_inner_size(tao::dpi::LogicalSize::new(970., 740.));
    if std::env::var_os("CK_SECOND").is_some() {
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
        .with_navigation_handler(|url| {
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
    let commands = events.create_proxy();
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        let mut cmd = [0; 1];
        while input.read_exact(&mut cmd).is_ok() && matches!(cmd[0], PRINT | FOCUS) {
            if commands.send_event(cmd[0]).is_err() {
                return;
            }
        }
        let _ = commands.send_event(CLOSE);
    });
    let mut ready = false;
    let mut modifiers = ModifiersState::empty();
    window.set_visible(true);
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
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
                    KeyCode::KeyW if modifiers == shortcut => *flow = ControlFlow::Exit,
                    // The owner rechecks the reviewed edition before accepting a request.
                    KeyCode::KeyP if ready && modifiers == shortcut => reply(PRINT),
                    _ => {}
                }
            }
            Event::UserEvent(READY) if !ready => {
                ready = true;
                reply(READY);
            }
            Event::UserEvent(FOCUS) => {
                window.set_minimized(false);
                window.set_focus();
            }
            Event::UserEvent(PRINT) if ready => {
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
