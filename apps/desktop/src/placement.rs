use super::*;
use vault::Placement;
#[cfg(windows)]
mod native;
#[cfg(windows)]
pub(crate) use native::drop_placement;

// GPUI posts display changes asynchronously after SetWindowPlacement.
// On Windows 0.3.0 uses the HMONITOR value as DisplayId. Read it directly
// so a snapshot taken during window creation cannot save the previous display.
#[cfg(windows)]
pub(super) fn monitor(w: &Window) -> Option<DisplayId> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow};
    let RawWindowHandle::Win32(h) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    // SAFETY: the window owns this HWND for the duration of the call.
    let id = unsafe { MonitorFromWindow(h.hwnd.get() as _, MONITOR_DEFAULTTONULL) };
    (!id.is_null()).then(|| DisplayId::new(id as u64))
}

pub(crate) fn parent_display(w: &Window, cx: &App) -> Option<DisplayId> {
    #[cfg(windows)]
    if let Some(id) = monitor(w) {
        return Some(id);
    }
    w.display(cx).map(|d| d.id())
}

pub(super) fn capture(w: &Window, cx: &App) -> Option<Placement> {
    #[cfg(windows)]
    let d = {
        let id = monitor(w)?;
        cx.displays().into_iter().find(|d| d.id() == id)?
    };
    #[cfg(not(windows))]
    let d = w.display(cx)?;
    let legacy = d.uuid().ok().map(|u| u.to_string());
    #[cfg(windows)]
    let legacy = native::monitor_key(d.id()).or(legacy);
    capture_on(w, d.visible_bounds().origin, legacy)
}

fn capture_on(w: &Window, origin: Point<Pixels>, display: Option<String>) -> Option<Placement> {
    let mode = w.window_bounds();
    let b = mode.get_bounds();
    let size = [b.size.width, b.size.height].map(|n| f32::from(n).round() as u32);
    if size.iter().any(|v| !(1..=65536).contains(v)) {
        return None;
    }
    Some(Placement {
        display,
        offset: [b.origin.x - origin.x, b.origin.y - origin.y].map(|n| f32::from(n).round() as i32),
        size,
        maximized: matches!(mode, WindowBounds::Maximized(_)),
    })
}

// Query the OS without activating windows or disclosing native handles.
// GPUI can still be processing a move or a DPI notification at this point.
#[cfg(windows)]
fn native_state(w: &Window) -> Option<serde_json::Value> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::{
            ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow,
        },
        UI::{
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::GetFocus,
            WindowsAndMessaging::{
                GetClientRect, GetForegroundWindow, GetWindowRect, IsChild, IsIconic, IsZoomed,
            },
        },
    };
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    let hwnd = handle.hwnd.get() as HWND;
    let edges = |r: RECT| [r.left, r.top, r.right, r.bottom];
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut frame = RECT::default();
    let mut client = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: handles are borrowed on the owning UI thread. The synchronous
    // queries write only into the local structs above.
    unsafe {
        let minimized = IsIconic(hwnd) != 0;
        let focus = GetFocus();
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        let known = !monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0;
        let frame_known = !minimized && GetWindowRect(hwnd, &mut frame) != 0;
        let client_known = !minimized
            && GetClientRect(hwnd, &mut client) != 0
            && ClientToScreen(hwnd, &mut origin) != 0;
        Some(serde_json::json!({
            "foreground":GetForegroundWindow() == hwnd,
            "keyboardFocus":focus == hwnd || (!focus.is_null() && IsChild(hwnd, focus) != 0),
            "minimized":minimized,
            "zoomed":IsZoomed(hwnd) != 0,
            "dpi":std::num::NonZeroU32::new(GetDpiForWindow(hwnd)),
            "screenPx":known.then(|| edges(info.rcMonitor)),
            "workPx":known.then(|| edges(info.rcWork)),
            "framePx":frame_known.then(|| edges(frame)),
            "clientPx":client_known.then(|| [origin.x,origin.y,origin.x + client.right,origin.y + client.bottom])
        }))
    }
}

// Geometry is live state. Reading it must not activate a window, persist a
// layout or invalidate stable view IDs merely because the user moved a window.
pub(crate) fn window_state(w: &Window, screens: &[Screen], cx: &App) -> serde_json::Value {
    use serde_json::json;
    #[cfg(windows)]
    let id = {
        let _ = cx;
        monitor(w)
    };
    #[cfg(not(windows))]
    let id = parent_display(w, cx);
    let screen = screens.iter().find(|s| Some(s.id) == id);
    let placement = screen.and_then(|s| capture_on(w, s.work.origin, None));
    let viewport = w.viewport_size();
    #[cfg(windows)]
    let native = native_state(w);
    #[cfg(not(windows))]
    let native = None::<serde_json::Value>;
    json!({
        "native":native,
        "active":w.is_window_active(),
        "visible":w.is_visible(),
        "fullscreen":w.is_fullscreen(),
        "scaleFactor":w.scale_factor(),
        "clientSize":[f32::from(viewport.width), f32::from(viewport.height)],
        "screen":screen.map(|s| s.number),
        "displayIdentity":screen.map(Screen::identity_kind),
        "primary":screen.map(|s| s.primary),
        "allowed":screen.map(|s| s.allowed),
        "workSize":screen.map(|s| [f32::from(s.work.size.width),f32::from(s.work.size.height)]),
        "restoreOffset":placement.as_ref().map(|p| p.offset),
        "restoreSize":placement.as_ref().map(|p| p.size),
        "maximized":placement.as_ref().map(|p| p.maximized)
    })
}

pub(super) fn restore(
    saved: Option<&Placement>,
    parent: Option<DisplayId>,
    default: [f32; 2],
    cx: &App,
) -> Option<(Option<DisplayId>, WindowBounds)> {
    let screens = screens(parent, cx);
    let target = choose(&screens, saved, parent.is_none())?;
    let b = fit(target.work, saved, default);
    let bounds = if saved.is_some_and(|p| p.maximized) {
        WindowBounds::Maximized(b)
    } else {
        WindowBounds::Windowed(b)
    };
    Some((Some(target.id), bounds))
}

pub(crate) struct Screen {
    pub id: DisplayId,
    pub number: usize,
    pub uuid: Option<String>,
    pub legacy_uuid: Option<String>,
    pub allowed: bool,
    pub primary: bool,
    pub preferred: bool,
    pub current: bool,
    pub work: Bounds<Pixels>,
}

pub(crate) fn screens(parent: Option<DisplayId>, cx: &App) -> Vec<Screen> {
    let primary = cx.primary_display().map(|d| d.id());
    let second = std::env::var_os("CK_SECOND").is_some();
    cx.displays()
        .into_iter()
        .enumerate()
        .map(|(i, d)| Screen {
            id: d.id(),
            number: i + 1,
            #[cfg(windows)]
            uuid: native::monitor_key(d.id()).or_else(|| d.uuid().ok().map(|u| u.to_string())),
            #[cfg(not(windows))]
            uuid: d.uuid().ok().map(|u| u.to_string()),
            legacy_uuid: d.uuid().ok().map(|u| u.to_string()),
            allowed: !second || primary.is_some_and(|id| id != d.id()),
            primary: Some(d.id()) == primary,
            preferred: Some(d.id()) == parent.or(primary),
            current: Some(d.id()) == parent,
            work: d.visible_bounds(),
        })
        .collect()
}

pub(crate) fn choose<'a>(
    screens: &'a [Screen],
    saved: Option<&Placement>,
    startup: bool,
) -> Option<&'a Screen> {
    let mut allowed = screens.iter().filter(|screen| screen.allowed);
    saved
        .and_then(|s| s.display.as_ref())
        .and_then(|id| allowed.clone().find(|s| s.matches(id)))
        .or_else(|| {
            allowed
                .clone()
                .find(|s| if startup { s.primary } else { s.preferred })
        })
        .or_else(|| allowed.next())
}

impl Screen {
    pub(crate) fn identity_kind(&self) -> &'static str {
        if self.uuid.is_none() {
            "none"
        } else if self.uuid != self.legacy_uuid {
            "monitor"
        } else {
            "platform"
        }
    }

    pub(crate) fn matches(&self, id: &str) -> bool {
        self.uuid.as_deref() == Some(id) || self.legacy_uuid.as_deref() == Some(id)
    }

    pub(crate) fn fingerprint(&self) -> serde_json::Value {
        let b = self.work;
        serde_json::json!([
            self.number,
            self.uuid,
            self.legacy_uuid,
            self.allowed,
            self.primary,
            self.preferred,
            self.current,
            f32::from(b.origin.x),
            f32::from(b.origin.y),
            f32::from(b.size.width),
            f32::from(b.size.height)
        ])
    }

    pub(crate) fn centered(&self, size: [f32; 2]) -> Placement {
        self.at(fit(self.work, None, size), false)
    }

    pub(crate) fn fitted(&self, saved: &Placement) -> Placement {
        self.at(
            fit(self.work, Some(saved), saved.size.map(|n| n as f32)),
            saved.maximized,
        )
    }

    fn at(&self, b: Bounds<Pixels>, maximized: bool) -> Placement {
        let offset = b.origin - self.work.origin;
        Placement {
            display: self.uuid.clone(),
            offset: [offset.x, offset.y].map(|n| f32::from(n).round() as i32),
            size: [b.size.width, b.size.height].map(|n| f32::from(n).round() as u32),
            maximized,
        }
    }
}

fn fit(work: Bounds<Pixels>, saved: Option<&Placement>, default: [f32; 2]) -> Bounds<Pixels> {
    // WindowBounds describes the client rectangle. Leave space for the OS frame.
    let axis = |i: usize, span: Pixels, margin: f32, min: f32| {
        let span = f32::from(span).max(1.);
        let margin = margin.min((span - 1.) / 2.);
        let max = span - margin * 2.;
        let size = saved
            .map_or(default[i], |s| s.size[i] as f32)
            .clamp(min.min(max), max);
        let offset = saved
            .map_or((span - size) / 2., |s| s.offset[i] as f32)
            .clamp(margin, (span - size - margin).max(margin));
        (px(offset), px(size))
    };
    let (x, width) = axis(0, work.size.width, 8., 320.);
    let (y, height) = axis(1, work.size.height, 24., 220.);
    bounds(work.origin + point(x, y), size(width, height))
}

#[cfg(test)]
mod tests {
    use super::{Placement, fit};
    use gpui::{bounds, point, px, size};
    #[test]
    fn clamps_to_negative_monitor_without_losing_titlebar() {
        let work = bounds(point(px(-1280.), px(-90.)), size(px(1280.), px(720.)));
        let mut p = Placement {
            size: [3840, 1200],
            offset: [i32::MIN, i32::MAX],
            display: None,
            maximized: true,
        };
        let b = fit(work, Some(&p), [700., 590.]);
        assert_eq!(b.origin, point(px(-1272.), px(-66.)));
        assert_eq!(b.size, size(px(1264.), px(672.)));
        p.offset = [121, 99];
        p.size = [610, 410];
        let b = fit(work, Some(&p), [700., 590.]);
        assert_eq!(b.origin, point(px(-1159.), px(9.)));
        assert_eq!(b.size, size(px(610.), px(410.)));
    }
}
