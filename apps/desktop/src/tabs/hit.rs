//! Match a captured mouse release to a live window of this process. No drag
//! payload is sent to the window system, only the coordinates of the release.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub(super) type Hit = (AnyWindowHandle, Point<Pixels>);

fn find(
    source: &Window,
    cx: &mut App,
    local_at: impl Fn(&Window) -> Option<Point<Pixels>>,
) -> Option<Hit> {
    let source_id = source.window_handle().window_id();
    for target in cx.windows() {
        if target.window_id() == source_id {
            continue;
        }
        let hit = target.update(cx, |_, w, _| {
            let local = local_at(w)?;
            let viewport = Bounds::new(point(px(0.), px(0.)), w.viewport_size());
            // Transfer handlers subtract the destination's GPUI origin. Screen
            // units can differ between displays, especially on mixed-DPI setups.
            viewport.contains(&local).then(|| w.bounds().origin + local)
        });
        if let Ok(Some(screen)) = hit {
            return Some((target, screen));
        }
    }
    None
}

#[cfg(windows)]
fn hwnd(w: &Window) -> Option<windows_sys::Win32::Foundation::HWND> {
    let RawWindowHandle::Win32(h) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    Some(h.hwnd.get() as _)
}

#[cfg(windows)]
pub(super) fn screen_position(
    source: &Window,
    pos: Point<Pixels>,
) -> Option<windows_sys::Win32::Foundation::POINT> {
    use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::ClientToScreen};
    let physical = |v: Pixels| (f32::from(v) * source.scale_factor()).round() as i32;
    let mut screen = POINT {
        x: physical(pos.x),
        y: physical(pos.y),
    };
    // SAFETY: the source owns the handle and the point is writable.
    if unsafe { ClientToScreen(hwnd(source)?, &mut screen) } == 0 {
        return None;
    }
    Some(screen)
}

#[cfg(windows)]
pub(super) fn at(source: &Window, pos: Point<Pixels>, cx: &mut App) -> Option<Hit> {
    use windows_sys::Win32::{
        Graphics::Gdi::ScreenToClient, UI::WindowsAndMessaging::WindowFromPoint,
    };
    let screen = screen_position(source, pos)?;
    // SAFETY: the returned HWND is only used for identity comparison.
    let top = unsafe { WindowFromPoint(screen) };
    find(source, cx, |w| {
        let handle = hwnd(w)?;
        if handle != top {
            return None;
        }
        let mut p = screen;
        // SAFETY: the matching window is borrowed throughout this callback.
        if unsafe { ScreenToClient(handle, &mut p) } == 0 {
            return None;
        }
        Some(point(
            px(p.x as f32 / w.scale_factor()),
            px(p.y as f32 / w.scale_factor()),
        ))
    })
}

#[cfg(target_os = "macos")]
pub(super) fn at(source: &Window, pos: Point<Pixels>, cx: &mut App) -> Option<Hit> {
    use objc2::{MainThreadMarker, rc::Retained};
    use objc2_app_kit::{NSView, NSWindow};
    use objc2_foundation::NSPoint;
    fn native(w: &Window, _: MainThreadMarker) -> Option<Retained<NSWindow>> {
        let handle = HasWindowHandle::window_handle(w).ok()?;
        let RawWindowHandle::AppKit(raw) = handle.as_raw() else {
            return None;
        };
        // SAFETY: raw-window-handle lends the NSView for the handle lifetime.
        // AppKit is accessed only on the main thread. window() retains its result.
        let view = unsafe { raw.ns_view.cast::<NSView>().as_ref() };
        view.window()
    }
    let main = MainThreadMarker::new()?;
    // GPUI's AppKit mouse event uses window base coordinates with Y flipped.
    let local = NSPoint::new(
        f32::from(pos.x) as f64,
        f32::from(source.viewport_size().height - pos.y) as f64,
    );
    let screen = native(source, main)?.convertPointToScreen(local);
    let number = NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(screen, 0, main);
    if number <= 0 {
        return None;
    }
    find(source, cx, |w| {
        let target = native(w, main)?;
        if target.windowNumber() != number {
            return None;
        }
        let p = target.convertPointFromScreen(screen);
        Some(point(
            px(p.x as f32),
            w.viewport_size().height - px(p.y as f32),
        ))
    })
}

#[cfg(target_os = "linux")]
pub(super) fn at(source: &Window, pos: Point<Pixels>, cx: &mut App) -> Option<Hit> {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    use x11rb::{protocol::xproto::ConnectionExt, xcb_ffi::XCBConnection};
    fn xid(w: &Window) -> Option<u32> {
        let RawWindowHandle::Xcb(h) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
            return None;
        };
        Some(h.window.get())
    }
    let display = source.display_handle().ok()?;
    // Wayland has no global surface hit test. Do not infer the target from
    // overlapping window-local bounds or the last cached mouse position.
    let RawDisplayHandle::Xcb(raw) = display.as_raw() else {
        return None;
    };
    let id = xid(source)?;
    let physical =
        |p: Pixels| i16::try_from((f32::from(p) * source.scale_factor()).round() as i32).ok();
    let (x, y) = (physical(pos.x)?, physical(pos.y)?);
    // SAFETY: GPUI keeps the borrowed connection alive through this function.
    // The wrapper does not own it or poll the application event queue.
    let conn =
        unsafe { XCBConnection::from_raw_xcb_connection(raw.connection?.as_ptr(), false) }.ok()?;
    let root = conn.get_geometry(id).ok()?.reply().ok()?.root;
    // TranslateCoordinates returns the uppermost mapped child at the event
    // point. Follow window-manager frames without inspecting other clients.
    let mut parent = root;
    let mut path = Vec::new();
    for _ in 0..12 {
        let reply = conn
            .translate_coordinates(id, parent, x, y)
            .ok()?
            .reply()
            .ok()?;
        if !reply.same_screen || parent == id {
            return None;
        }
        if parent != root {
            path.push((parent, reply.dst_x, reply.dst_y));
        }
        if reply.child == 0 {
            break;
        }
        parent = reply.child;
    }
    find(source, cx, |w| {
        let target = xid(w)?;
        let (_, x, y) = *path.iter().find(|(window, _, _)| *window == target)?;
        Some(point(
            px(f32::from(x) / w.scale_factor()),
            px(f32::from(y) / w.scale_factor()),
        ))
    })
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub(super) fn at(_: &Window, _: Point<Pixels>, _: &mut App) -> Option<Hit> {
    None
}
