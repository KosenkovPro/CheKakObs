//! Test windows receive their scripted events directly from GPUI. Do not mix
//! those with desktop typing or pointer movement while a smoke window has focus.
//! Leave system shortcuts, non-client controls and window management alone.
use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

thread_local! {
    pub(super) static SCRIPTED:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
}

// The Windows backend translates accelerators before dispatching WM_KEYDOWN
// to the window procedure. Only the test application's GPUI actions are gated.
pub(super) fn install(cx: &mut gpui::App) {
    let mut reported = false;
    cx.intercept_keystrokes(move |event, window, cx| {
        if SCRIPTED.get() || (event.keystroke.modifiers.alt && event.keystroke.key == "f4") {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        if !reported {
            reported = true;
            eprintln!("Ignored unscripted GPUI keystroke in synthetic window");
        }
    })
    .detach();
}

pub(crate) fn isolate(w: &Window) {
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w).unwrap().as_raw() else {
        return;
    };
    // SAFETY: this is our own live test HWND on the window thread. Reinstalling
    // the same proc and id updates one entry. No reference data is retained.
    assert_ne!(
        unsafe { SetWindowSubclass(handle.hwnd.get() as HWND, Some(messages), 1, 0) },
        0
    );
}

unsafe extern "system" fn messages(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN..=WM_DEADCHAR | WM_IME_COMPOSITION | WM_PASTE | WM_CUT | WM_CLEAR => {
            // Do not store keys, characters or clipboard data.
            static FIRST: std::sync::Once = std::sync::Once::new();
            FIRST.call_once(|| {
                use std::io::Write;
                let _ = writeln!(
                    std::io::stderr(),
                    "Ignored native text or key input in synthetic GPUI window"
                );
            });
            return 0;
        }
        WM_MOUSEFIRST..=WM_MOUSELAST => return 0,
        WM_NCDESTROY => {
            // SAFETY: remove only this test subclass before the HWND expires.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(messages), id);
            }
        }
        _ => {}
    }
    // SAFETY: forward the original message to the remaining window procedures.
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}
