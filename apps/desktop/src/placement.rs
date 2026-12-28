use super::*;
use vault::Placement;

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

pub(super) fn capture(w: &Window, cx: &App) -> Option<Placement> {
    #[cfg(windows)]
    let d = {
        let id = monitor(w)?;
        cx.displays().into_iter().find(|d| d.id() == id)?
    };
    #[cfg(not(windows))]
    let d = w.display(cx)?;
    let origin = d.visible_bounds().origin;
    let mode = w.window_bounds();
    let b = mode.get_bounds();
    let size = [b.size.width, b.size.height].map(|n| f32::from(n).round() as u32);
    if size.iter().any(|v| !(1..=65536).contains(v)) {
        return None;
    }
    Some(Placement {
        display: d.uuid().ok().map(|u| u.to_string()),
        offset: [b.origin.x - origin.x, b.origin.y - origin.y].map(|n| f32::from(n).round() as i32),
        size,
        maximized: matches!(mode, WindowBounds::Maximized(_)),
    })
}

pub(super) fn restore(
    saved: Option<&Placement>,
    parent: Option<DisplayId>,
    default: [f32; 2],
    cx: &App,
) -> Option<(Option<DisplayId>, WindowBounds)> {
    let primary = cx.primary_display().map(|d| d.id());
    let second = std::env::var_os("CK_SECOND").is_some();
    if second && primary.is_none() {
        return None;
    }
    let displays = cx.displays();
    let allowed = |id| !second || Some(id) != primary;
    let target = saved
        .and_then(|s| s.display.as_ref())
        .and_then(|id| {
            displays
                .iter()
                .find(|d| allowed(d.id()) && d.uuid().is_ok_and(|u| u.to_string() == *id))
        })
        .or_else(|| {
            displays
                .iter()
                .find(|d| allowed(d.id()) && Some(d.id()) == parent.or(primary))
        })
        .or_else(|| displays.iter().find(|d| allowed(d.id())))?;
    let b = fit(target.visible_bounds(), saved, default);
    let bounds = if saved.is_some_and(|p| p.maximized) {
        WindowBounds::Maximized(b)
    } else {
        WindowBounds::Windowed(b)
    };
    Some((Some(target.id()), bounds))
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
