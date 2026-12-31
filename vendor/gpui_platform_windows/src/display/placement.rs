//! CheKakObs Windows placement support.
//! Win32 WINDOWPLACEMENT uses workspace coordinates for ordinary top-level
//! windows. GPUI and SetWindowPos use screen coordinates in the same DPI space.
//! https://learn.microsoft.com/windows/win32/api/winuser/ns-winuser-windowplacement
use super::{WindowsDisplay, available_monitors};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow},
    UI::WindowsAndMessaging::*,
};

fn workspace_window(hwnd: HWND) -> bool {
    // SAFETY: this window is owned by the UI thread throughout dispatch.
    unsafe {
        GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
            && GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CHILD.0 == 0
    }
}

// Compute both position and extent relative to the original work area.
// Retain the entry rectangle across repeated DPI changes to avoid accumulating
// rounding errors when a laptop is docked and undocked.
fn remap_axis(
    start: i32,
    span: i32,
    old_start: i32,
    new_start: i32,
    new_end: i32,
    ratio: f64,
    resizable: bool,
) -> (i32, i32) {
    let available = (new_end - new_start).max(1);
    let scaled = (f64::from(span) * ratio).round().max(1.) as i32;
    let length = if resizable {
        scaled.min(available)
    } else {
        scaled
    };
    let delta = ((f64::from(start) - f64::from(old_start)) * ratio).round() as i32;
    let position = new_start + delta.clamp(0, (available - length).max(0));
    (position, length)
}

impl WindowsDisplay {
    pub(crate) fn restore_from(
        &self,
        old: Self,
        rect: RECT,
        maximized: bool,
        resizable: bool,
    ) -> RECT {
        let work = self.work_area;
        if work.right <= work.left
            || work.bottom <= work.top
            || (self.handle == old.handle
                && self.scale_factor == old.scale_factor
                && work == old.work_area
                && self.physical_bounds == old.physical_bounds)
        {
            return rect;
        }
        if maximized {
            return work;
        }
        let ratio = f64::from(self.scale_factor) / f64::from(old.scale_factor);
        let (left, width) = remap_axis(
            rect.left,
            rect.right - rect.left,
            old.work_area.left,
            work.left,
            work.right,
            ratio,
            resizable,
        );
        let (top, height) = remap_axis(
            rect.top,
            rect.bottom - rect.top,
            old.work_area.top,
            work.top,
            work.bottom,
            ratio,
            resizable,
        );
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    fn translate(&self, hwnd: HWND, mut rect: RECT, sign: i32) -> RECT {
        if workspace_window(hwnd) {
            let x = self.workspace_offset.x * sign;
            let y = self.workspace_offset.y * sign;
            rect.left += x;
            rect.right += x;
            rect.top += y;
            rect.bottom += y;
        }
        rect
    }

    pub(crate) fn screen_rect(&self, hwnd: HWND, rect: RECT) -> RECT {
        self.translate(hwnd, rect, 1)
    }

    pub(crate) fn placement_rect(&self, hwnd: HWND, rect: RECT) -> RECT {
        self.translate(hwnd, rect, -1)
    }

    fn caption_visible(&self, rect: RECT) -> bool {
        let work = self.work_area;
        let px = |n: f32| (n * self.scale_factor).round() as i32;
        // Allow the invisible resize frame above the work area on maximized
        // windows. Leave intentionally straddled windows where the user put them.
        let overlap = rect.right.min(work.right) - rect.left.max(work.left);
        overlap >= px(96.).min(rect.right - rect.left)
            && rect.top >= work.top - px(12.)
            && rect.top + px(32.) <= work.bottom
    }
}

// Called after the display broadcast, when Windows has had a chance to move
// the window itself. Never change activation, z-order, or the user's focus.
pub(crate) fn recover_display(
    hwnd: HWND,
    resizable: bool,
    fullscreen: bool,
) -> windows::core::Result<()> {
    if !workspace_window(hwnd) || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return Ok(());
    }
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect)? };
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width <= 0 || height <= 0 {
        return Ok(());
    }

    let nearest = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let second = std::env::var_os("CK_SECOND").is_some();
    let primary = WindowsDisplay::primary_monitor().map(|d| d.handle);
    let mut target = None;
    let mut reachable = false;
    let mut intersecting = 0;
    for monitor in available_monitors() {
        if second && primary.is_none_or(|id| id == monitor) {
            continue;
        }
        let Some(display) = WindowsDisplay::new(WindowsDisplay::display_id_for_monitor(monitor))
        else {
            continue;
        };
        let area = display.work_area;
        if area.left < rect.right
            && area.right > rect.left
            && area.top < rect.bottom
            && area.bottom > rect.top
        {
            intersecting += 1;
        }
        reachable |= display.caption_visible(rect);
        if target.is_none() || monitor == nearest {
            target = Some(display);
        }
    }
    let Some(display) = target else { return Ok(()) };
    if fullscreen {
        let bounds = display.physical_bounds();
        let x = bounds.origin.x.0;
        let y = bounds.origin.y.0;
        let w = bounds.size.width.0;
        let h = bounds.size.height.0;
        if w <= 0 || h <= 0 || (rect.left, rect.top, width, height) == (x, y, w, h) {
            return Ok(());
        }
        // SAFETY: this is the current top-level HWND on its UI thread.
        return unsafe {
            SetWindowPos(
                hwnd,
                None,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            )
        };
    }
    let work = display.work_area;
    let max_w = work.right - work.left;
    let max_h = work.bottom - work.top;
    if max_w <= 0 || max_h <= 0 {
        return Ok(());
    }
    let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
    // A visible caption alone is insufficient after a larger screen disappears.
    // Keep multi-monitor layouts and allow the invisible Windows resize frame.
    let frame = (16. * display.scale_factor).round() as i32;
    if reachable
        && (maximized
            || !resizable
            || intersecting > 1
            || (width <= max_w + frame && height <= max_h + frame))
    {
        return Ok(());
    }
    let fit = |span: i32, available: i32| {
        if maximized {
            available
        } else if resizable {
            span.min(available)
        } else {
            span
        }
    };
    let w = fit(width, max_w);
    let h = fit(height, max_h);
    let x = rect.left.clamp(work.left, (work.right - w).max(work.left));
    let y = rect.top.clamp(work.top, (work.bottom - h).max(work.top));
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::remap_axis;

    #[test]
    fn restore_position_is_relative_to_the_work_area_at_the_new_scale() {
        // Left-hand 150% display to a 100% display with a left taskbar.
        assert_eq!(remap_axis(-1800, 900, -1920, 48, 1920, 1. / 1.5, true), (128, 600));
        // A monitor above the desktop can have a negative work origin.
        assert_eq!(remap_axis(164, 400, 64, -1200, -80, 1.25, true), (-1075, 500));
        assert_eq!(remap_axis(990, 500, 0, 0, 1024, 1., true), (524, 500));
        assert_eq!(remap_axis(-50, 1800, 0, 0, 1024, 1., true), (0, 1024));
        assert_eq!(remap_axis(-50, 1800, 0, 0, 1024, 1., false), (0, 1800));
    }
}
