//! Bridge a focused WKWebView shortcut to the existing owner event channel.
use super::{Signal, WebView};
use std::ffi::c_void;
use wry::WebViewExtMacOS;

type Sender = async_channel::Sender<Signal>;

unsafe extern "C" {
    fn ck_web_find_install(
        view: *const c_void,
        action: extern "C" fn(*const c_void) -> bool,
        context: *const c_void,
    ) -> *mut c_void;
    fn ck_web_find_remove(token: *mut c_void);
}

pub(super) struct Shortcut {
    monitor: *mut c_void,
    _sender: Box<Sender>,
}

extern "C" fn request(context: *const c_void) -> bool {
    // SAFETY: the local monitor and its owner are confined to the AppKit
    // thread. Drop removes the monitor before releasing this allocation.
    let sender = unsafe { &*context.cast::<Sender>() };
    sender.try_send(Signal::Move(crate::web::Op::Find)).is_ok()
}

impl Shortcut {
    pub(super) fn new(view: &WebView, sender: Sender) -> Self {
        let sender = Box::new(sender);
        let web = view.webview();
        // SAFETY: Wry returns a live WKWebView (an NSView). The monitor
        // captures it weakly and the boxed sender has a stable address.
        let monitor = unsafe {
            ck_web_find_install(
                std::ptr::from_ref(&*web).cast(),
                request,
                std::ptr::from_ref(&*sender).cast(),
            )
        };
        Self {
            monitor,
            _sender: sender,
        }
    }
}

impl Drop for Shortcut {
    fn drop(&mut self) {
        // SAFETY: this is the unique owner of the retained monitor token.
        unsafe { ck_web_find_remove(self.monitor) }
    }
}
