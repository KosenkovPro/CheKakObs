use super::*;
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::{
        DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICEW, EnumDisplayDevicesW, GetMonitorInfoW, HMONITOR,
        MONITOR_DEFAULTTONULL, MONITORINFOEXW, MonitorFromPoint,
    },
    UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME,
};

fn info(handle: HMONITOR) -> Option<MONITORINFOEXW> {
    let mut result = MONITORINFOEXW::default();
    result.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: MONITORINFO is the leading field, cbSize covers the device name.
    (unsafe { GetMonitorInfoW(handle, std::ptr::from_mut(&mut result).cast()) } != 0)
        .then_some(result)
}

// GPUI's Windows UUID derives from the source name (DISPLAY1, DISPLAY2, ...).
// Save a digest of the attached monitor interface when there is exactly one.
// For mirroring and virtual outputs keep GPUI's display UUID as the fallback.
pub(super) fn monitor_key(id: DisplayId) -> Option<String> {
    let adapter = info(u64::from(id) as HMONITOR)?;
    if !adapter.szDevice.contains(&0) {
        return None;
    }
    let mut found = None;
    for index in 0..64 {
        let mut device = DISPLAY_DEVICEW {
            cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: the adapter name is terminated and both buffers stay live.
        if unsafe {
            EnumDisplayDevicesW(
                adapter.szDevice.as_ptr(),
                index,
                &mut device,
                EDD_GET_DEVICE_INTERFACE_NAME,
            )
        } == 0
        {
            return found;
        }
        if device.StateFlags & DISPLAY_DEVICE_ACTIVE == 0 {
            continue;
        }
        if found.is_some() {
            return None;
        }
        let end = device.DeviceID.iter().position(|&n| n == 0)?;
        if end == 0 || end + 1 == device.DeviceID.len() {
            return None;
        }
        let interface = String::from_utf16(&device.DeviceID[..end]).ok()?;
        found = Some(crate::mcp_session::digest_hex(&format!(
            "ck-monitor-v1/{}",
            interface.to_ascii_uppercase()
        )));
    }
    None
}

// A desktop coordinate measured in the source window's logical units cannot
// be compared to logical rectangles scaled independently on other displays.
pub(crate) fn drop_placement(position: POINT, cx: &App) -> Option<Placement> {
    // SAFETY: the point is passed by value, no handle ownership is transferred.
    let handle = unsafe { MonitorFromPoint(position, MONITOR_DEFAULTTONULL) };
    if handle.is_null() {
        return None;
    }
    let work = info(handle)?.monitorInfo.rcWork;
    let id = DisplayId::new(handle as u64);
    let screen = screens(None, cx)
        .into_iter()
        .find(|s| s.allowed && s.id == id)?;
    let axis = |cursor: i32, start: i32, end: i32, logical: Pixels, grab: f64| {
        let span = f64::from(end) - f64::from(start);
        if span <= 0. {
            return None;
        }
        let position =
            (f64::from(cursor) - f64::from(start)) * f64::from(f32::from(logical)) / span;
        Some((position - grab).round() as i32)
    };
    let offset = [
        axis(
            position.x,
            work.left,
            work.right,
            screen.work.size.width,
            80.,
        )?,
        axis(
            position.y,
            work.top,
            work.bottom,
            screen.work.size.height,
            18.,
        )?,
    ];
    Some(Placement {
        display: Some(screen.uuid?),
        offset,
        size: [740, 600],
        maximized: false,
    })
}
