//! Read-only platform geometry for desktop_views. Never reveal native handles.
use super::*;
#[cfg(target_os = "linux")]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{Value, json};

fn edges(b: Bounds<Pixels>, scale: f32) -> [i32; 4] {
    [b.left(), b.top(), b.right(), b.bottom()].map(|v| (f32::from(v) * scale).round() as i32)
}

#[cfg(target_os = "macos")]
pub(super) fn state(w: &Window, cx: &App) -> Option<Value> {
    let window = appkit_window(w, objc2::MainThreadMarker::new()?)?;
    let display = w.display(cx)?;
    let scale = window.backingScaleFactor() as f32;
    let frame = w.bounds();
    let outer = window.frame();
    let inner = window.contentRectForFrameRect(outer);
    let offset = point(
        px((inner.origin.x - outer.origin.x) as f32),
        px((outer.origin.y + outer.size.height - inner.origin.y - inner.size.height) as f32),
    );
    let client = bounds(
        frame.origin + offset,
        size(px(inner.size.width as f32), px(inner.size.height as f32)),
    );
    let minimized = window.isMiniaturized();
    Some(json!({
        "backend":"appkit","coordinates":"display",
        "foreground":window.isKeyWindow(),"keyboardFocus":window.isKeyWindow(),
        "minimized":minimized,"zoomed":window.isZoomed(),"dpi":(96.*scale).round() as u32,
        "workPx":edges(display.visible_bounds(),scale),"screenPx":edges(display.bounds(),scale),
        "framePx":(!minimized).then(||edges(frame,scale)),
        "clientPx":(!minimized).then(||edges(client,scale))
    }))
}

#[cfg(target_os = "linux")]
pub(super) fn state(w: &Window, cx: &App) -> Option<Value> {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    use x11rb::{
        protocol::xproto::{AtomEnum, ConnectionExt},
        xcb_ffi::XCBConnection,
    };
    let handle = HasWindowHandle::window_handle(w).ok()?;
    let scale = w.scale_factor() / gpui_platform_linux::interface_zoom_factor();
    let display = w.display(cx);
    let mut result = json!({
        "backend":"wayland","coordinates":"surface","dpi":(96.*scale).round() as u32,
        "foreground":w.is_window_active(),"keyboardFocus":null,
        "zoomed":w.is_maximized(),"minimized":null,
        "screenPx":null,"workPx":null,"framePx":null,"clientPx":null
    });
    let RawWindowHandle::Xcb(xid) = handle.as_raw() else {
        if !matches!(handle.as_raw(), RawWindowHandle::Wayland(_)) {
            return None;
        }
        // No absolute coordinates or global input-focus queries on Wayland.
        let viewport = w.viewport_size();
        result["clientPx"] = json!(edges(
            bounds(point(px(0.), px(0.)), viewport),
            w.scale_factor()
        ));
        return Some(result);
    };
    let display_handle = w.display_handle().ok()?;
    let RawDisplayHandle::Xcb(raw) = display_handle.as_raw() else {
        return None;
    };
    // SAFETY: non-owning wrapper. The GPUI display handle outlives all queries.
    let conn =
        unsafe { XCBConnection::from_raw_xcb_connection(raw.connection?.as_ptr(), false) }.ok()?;
    let id = xid.window.get();
    let geometry = conn.get_geometry(id).ok()?.reply().ok()?;
    let root = geometry.root;
    let position = conn.translate_coordinates(id, root, 0, 0).ok()?;
    let input = conn.get_input_focus().ok()?;
    let atom = |name: &[u8]| conn.intern_atom(true, name).ok();
    let active = atom(b"_NET_ACTIVE_WINDOW");
    let extents = atom(b"_NET_FRAME_EXTENTS");
    let wm_state = atom(b"WM_STATE");
    let property = |window, name: u32, count| {
        if name == 0 {
            return None;
        }
        let reply = conn
            .get_property(false, window, name, AtomEnum::ANY, 0, count)
            .ok()?
            .reply()
            .ok()?;
        Some(reply.value32()?.collect::<Vec<_>>())
    };
    let foreground = active
        .and_then(|c| property(root, c.reply().ok()?.atom, 1))
        .and_then(|v| v.first().map(|n| *n == id));
    let border = extents.and_then(|c| property(id, c.reply().ok()?.atom, 4));
    let minimized = wm_state
        .and_then(|c| property(id, c.reply().ok()?.atom, 1))
        .and_then(|v| v.first().map(|n| *n == 3));
    let focus = input.reply().ok().and_then(|r| {
        let mut current = r.focus;
        for _ in 0..12 {
            if current == id {
                return Some(true);
            }
            if current <= 1 || current == root {
                return Some(false);
            }
            current = conn.query_tree(current).ok()?.reply().ok()?.parent;
        }
        None
    });
    let p = position.reply().ok()?;
    let (x, y) = (i32::from(p.dst_x), i32::from(p.dst_y));
    let (right, bottom) = (
        x + i32::from(geometry.width),
        y + i32::from(geometry.height),
    );
    let visible = p.same_screen && minimized != Some(true);
    let frame = border.filter(|_| visible).and_then(|v| {
        let [l, r, t, b] = <[u32; 4]>::try_from(v).ok()?;
        if [l, r, t, b].iter().any(|n| *n > 65535) {
            return None;
        }
        Some([
            x - l as i32,
            y - t as i32,
            right + r as i32,
            bottom + b as i32,
        ])
    });
    Some(json!({
        "backend":"x11","coordinates":"root","dpi":(96.*scale).round() as u32,
        "foreground":foreground,"keyboardFocus":focus,"zoomed":w.is_maximized(),"minimized":minimized,
        "screenPx":display.as_ref().map(|d|edges(d.bounds(),scale)),
        "workPx":display.as_ref().map(|d|edges(d.visible_bounds(),scale)),
        "framePx":frame,"clientPx":visible.then_some([x,y,right,bottom])
    }))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn state(_: &Window, _: &App) -> Option<Value> {
    None
}
