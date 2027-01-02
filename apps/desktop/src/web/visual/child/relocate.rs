//! Move the live renderer so that scroll, selection and disclosure widgets
//! survive detaching, docking and closing a secondary window.
use super::{Native, Surface, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

impl Surface {
    pub(in crate::web) fn transfer(&self, window: &Window) -> bool {
        let mut slot = self.native.borrow_mut();
        let Some(child) = slot.as_mut() else {
            return true;
        };
        let host = window.window_handle().window_id();
        if host == child.host {
            return true;
        }
        let visible = child.visible;
        if visible && child.view.set_visible(false).is_err() {
            return false;
        }
        if move_view(child, window).is_none() {
            if visible {
                let _ = child.view.set_visible(true);
            }
            return false;
        }
        child.host = host;
        child.visible = false;
        child.bounds = [0; 4];
        true
    }
}

#[cfg(target_os = "macos")]
fn move_view(child: &mut Native, window: &Window) -> Option<()> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSView;
    use wry::WebViewExtMacOS;
    let _main = MainThreadMarker::new()?;
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(raw) = handle.as_raw() else {
        return None;
    };
    // SAFETY: GPUI lends its NSView for the handle lifetime on the AppKit thread.
    let parent = unsafe { raw.ns_view.cast::<NSView>().as_ref() };
    parent.window()?;
    parent.addSubview(&child.view.webview());
    Some(())
}

#[cfg(target_os = "linux")]
pub(super) fn xid(window: &Window) -> Option<u32> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(h) => Some(h.window.get()),
        RawWindowHandle::Xlib(h) => h.window.try_into().ok(),
        _ => None,
    }
}

// GTK creates a native child with the visual of its default X screen.
// A parent on another root (e.g. Xvfb screen 1) cannot use that visual.
// Fall back to the existing offscreen renderer for that parent.
#[cfg(target_os = "linux")]
pub(super) fn same_x_screen(window: &Window, parent: u32) -> Option<bool> {
    use gtk::glib::prelude::Cast;
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    use x11rb::{protocol::xproto::ConnectionExt, xcb_ffi::XCBConnection};

    let root = gtk::gdk::Display::default()?
        .default_screen()
        .root_window()?
        .downcast::<gdkx11::X11Window>()
        .ok()?;
    let display = window.display_handle().ok()?;
    let RawDisplayHandle::Xcb(raw) = display.as_raw() else {
        return None;
    };
    // SAFETY: GPUI owns the connection throughout this synchronous geometry
    // query. Dropping this wrapper neither closes it nor drains its events.
    let conn =
        unsafe { XCBConnection::from_raw_xcb_connection(raw.connection?.as_ptr(), false) }.ok()?;
    let geometry = conn.get_geometry(parent).ok()?.reply().ok()?;
    Some(u32::try_from(root.xid()).ok()? == geometry.root)
}

#[cfg(target_os = "linux")]
fn move_view(child: &mut Native, window: &Window) -> Option<()> {
    use gtk::{glib::prelude::Cast, prelude::WidgetExt};
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    use wry::WebViewExtUnix;
    use x11rb::{protocol::xproto::ConnectionExt, xcb_ffi::XCBConnection};
    // The offscreen view is owned only by the page. Its GPUI paint target
    // changes without moving a compositor surface.
    if child.offscreen.is_some() {
        return Some(());
    }
    let old = child.x_parent?;
    let new = xid(window)?;
    let top = child.view.webview().toplevel()?.window()?;
    let id = u32::try_from(top.downcast::<gdkx11::X11Window>().ok()?.xid()).ok()?;
    let display = window.display_handle().ok()?;
    let RawDisplayHandle::Xcb(raw) = display.as_raw() else {
        return None;
    };
    // SAFETY: the target window outlives this non-owning wrapper. Only query
    // and move our own child. Do not consume GPUI's X11 event queue.
    let conn =
        unsafe { XCBConnection::from_raw_xcb_connection(raw.connection?.as_ptr(), false) }.ok()?;
    if id == new || id == old || conn.query_tree(id).ok()?.reply().ok()?.parent != old {
        return None;
    }
    conn.reparent_window(id, new, 0, 0).ok()?.check().ok()?;
    child.x_parent = Some(new);
    Some(())
}
