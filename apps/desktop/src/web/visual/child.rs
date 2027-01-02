//! Place a WebKit child in the GPUI content rect. No URL is loaded by the
//! child. Navigation events carry indices into the owner's reviewed snapshot.
use super::Signal;
use gpui::{App, IntoElement, Styled, Window, WindowId, canvas};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wry::{NewWindowResponse, PageLoadEvent, WebView, WebViewBuilder};
#[cfg(target_os = "macos")]
mod find;
mod keys;
#[cfg(target_os = "linux")]
mod offscreen;
mod relocate;

struct Native {
    #[cfg(target_os = "macos")]
    _find: find::Shortcut,
    host: WindowId,
    view: Rc<WebView>,
    bounds: [i32; 4],
    visible: bool,
    zoom: u16,
    #[cfg(target_os = "linux")]
    offscreen: Option<offscreen::Frame>,
    #[cfg(target_os = "linux")]
    x_parent: Option<u32>,
    _life: Rc<()>,
}

pub(in crate::web) struct Surface {
    html: String,
    sender: async_channel::Sender<Signal>,
    native: RefCell<Option<Native>>,
    failed: Cell<bool>,
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.sender.close();
    }
}

fn rect([x, y, width, height]: [i32; 4]) -> wry::Rect {
    wry::Rect {
        position: wry::dpi::PhysicalPosition::new(x, y).into(),
        size: wry::dpi::PhysicalSize::new(width.max(1) as u32, height.max(1) as u32).into(),
    }
}

#[cfg(target_os = "macos")]
fn embed(builder: WebViewBuilder<'_>, w: &Window, _: &App) -> Option<WebView> {
    builder.build_as_child(w).ok()
}

#[cfg(target_os = "linux")]
fn embed(
    builder: WebViewBuilder<'_>,
    w: &Window,
    cx: &App,
    bounds: [i32; 4],
    tx: async_channel::Sender<Signal>,
) -> Option<(WebView, Option<offscreen::Frame>)> {
    use gtk::glib::prelude::ObjectExt;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle};
    use webkit2gtk::{HardwareAccelerationPolicy, SettingsExt, WebViewExt};
    use wry::{WebViewBuilderExtUnix, WebViewExtUnix};
    let handle = HasWindowHandle::window_handle(w).ok()?;
    if !gtk::is_initialized() {
        gtk::init().ok()?;
    }
    if !gtk::is_initialized_main_thread() {
        return None;
    }
    let xid = match handle.as_raw() {
        RawWindowHandle::Xcb(h) => Some(u64::from(h.window.get())),
        RawWindowHandle::Xlib(h) => Some(h.window),
        _ => None,
    };
    let (view, frame) = if let Some(xid) = xid
        && gtk::gdk::Display::default()?.type_().name() == "GdkX11Display"
        && u32::try_from(xid)
            .ok()
            .and_then(|id| relocate::same_x_screen(w, id))
            == Some(true)
    {
        // SAFETY: Xlib and XCB address the same X11 window by XID. The borrowed
        // GPUI handle remains live through construction on the owning UI thread.
        let parent =
            unsafe { WindowHandle::borrow_raw(RawWindowHandle::Xlib(XlibWindowHandle::new(xid))) };
        (builder.build_as_child(&parent).ok()?, None)
    } else {
        let frame = offscreen::Frame::new(bounds, tx.clone());
        let view = builder.build_gtk(&frame.host).ok()?;
        (view, Some(frame))
    };
    // Disable script markup before enabling host-side evaluation. The input
    // also has a script-src 'none' CSP, no handlers, forms or script nodes.
    let child = view.webview();
    let settings = WebViewExt::settings(&child)?;
    // When GTK owns keyboard focus, GPUI does not see the shortcut.
    // Send only a find request. The owner checks the binding and active page.
    gtk::prelude::WidgetExt::connect_key_press_event(&child, move |_, key| {
        use gtk::{gdk::ModifierType as M, glib::Propagation};
        let state = key.state();
        if state.contains(M::CONTROL_MASK)
            && !state.intersects(
                M::SHIFT_MASK
                    | M::MOD1_MASK
                    | M::SUPER_MASK
                    | M::META_MASK
                    | M::MOD4_MASK
                    | M::MOD5_MASK,
            )
            && matches!(key.keyval().to_unicode(), Some('f' | 'F' | 'а' | 'А'))
            && tx.try_send(Signal::Move(super::Op::Find)).is_ok()
        {
            Propagation::Stop
        } else {
            Propagation::Proceed
        }
    });
    settings.set_enable_javascript_markup(false);
    settings.set_enable_javascript(true);
    if let Some(frame) = &frame {
        settings.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Never);
        frame.show();
    }
    pump_gtk(cx);
    Some((view, frame))
}

#[cfg(target_os = "linux")]
thread_local! {
    static GTK_VIEWS: Cell<usize> = const { Cell::new(0) };
    static PUMP: Cell<bool> = const { Cell::new(false) };
}

#[cfg(target_os = "linux")]
fn pump_gtk(cx: &App) {
    GTK_VIEWS.set(GTK_VIEWS.get() + 1);
    if PUMP.replace(true) {
        return;
    }
    let background = cx.background_executor().clone();
    cx.foreground_executor()
        .spawn(async move {
            let context = gtk::glib::MainContext::default();
            loop {
                // Yield between batches. GTK callbacks never synchronously enter GPUI.
                for _ in 0..16 {
                    if !context.iteration(false) {
                        break;
                    }
                }
                if GTK_VIEWS.get() == 0 {
                    break;
                }
                background.timer(std::time::Duration::from_millis(12)).await;
            }
            PUMP.set(false);
        })
        .detach();
}

impl Drop for Native {
    fn drop(&mut self) {
        let _ = self.view.set_visible(false);
        #[cfg(target_os = "linux")]
        GTK_VIEWS.set(GTK_VIEWS.get().saturating_sub(1));
    }
}

impl Surface {
    pub(in crate::web) fn print_target(&self) -> Option<Rc<WebView>> {
        self.native
            .borrow()
            .as_ref()
            .filter(|v| v.visible)
            .map(|v| v.view.clone())
    }
    pub(in crate::web) fn new(html: String, sender: async_channel::Sender<Signal>) -> Rc<Self> {
        Rc::new(Self {
            html,
            sender,
            native: Default::default(),
            failed: Cell::new(false),
        })
    }
    pub(in crate::web) fn hide(&self) {
        if let Some(child) = self.native.borrow_mut().as_mut()
            && child.visible
        {
            let _ = child.view.set_visible(false);
            child.visible = false;
        }
    }
    pub(super) fn capture(&self, find: bool) -> Option<async_channel::Receiver<String>> {
        let native = self.native.borrow();
        let child = native.as_ref()?;
        let (tx, rx) = async_channel::bounded(1);
        // Only a constant, app-owned expression. Site scripts and IPC remain disabled.
        child
            .view
            .evaluate_script_with_callback(
                crate::web::site_worker::reader_script(find),
                move |json| {
                    let _ = tx.try_send(json);
                },
            )
            .ok()?;
        Some(rx)
    }
    fn mount(&self, bounds: [i32; 4], w: &Window, cx: &App) -> Option<Native> {
        let life = Rc::new(());
        let alive = Rc::downgrade(&life);
        let watchdog = alive.clone();
        let finished = Rc::new(Cell::new(false));
        let loaded_once = finished.clone();
        let navigation = self.sender.clone();
        let ready = self.sender.clone();
        let loaded = alive.clone();
        let builder = WebViewBuilder::new()
            .with_incognito(true)
            .with_devtools(false)
            .with_javascript_disabled()
            .with_bounds(rect(bounds))
            .with_html(self.html.clone())
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_drag_drop_handler(|_| true)
            .with_navigation_handler(move |url| {
                if alive.upgrade().is_none() {
                    return false;
                }
                if let Some(index) = url
                    .strip_prefix(vault::web::snapshot::NAV)
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|n| *n < 4096)
                {
                    let _ = navigation.try_send(Signal::Link(index));
                    return false;
                }
                url == "about:blank" || url.starts_with("about:blank#") || url.starts_with('#')
            })
            .with_on_page_load_handler(move |event, _| {
                if loaded.upgrade().is_some() && matches!(event, PageLoadEvent::Finished) {
                    loaded_once.set(true);
                    let _ = ready.try_send(Signal::Ready);
                }
            });
        #[cfg(target_os = "macos")]
        let view = embed(builder, w, cx)?;
        #[cfg(target_os = "linux")]
        let (view, offscreen) = embed(builder, w, cx, bounds, self.sender.clone())?;
        let timeout = cx
            .background_executor()
            .timer(std::time::Duration::from_secs(30));
        let sender = self.sender.clone();
        cx.foreground_executor()
            .spawn(async move {
                timeout.await;
                if watchdog.upgrade().is_some() && !finished.get() {
                    let _ = sender.try_send(Signal::Failed);
                }
            })
            .detach();
        Some(Native {
            #[cfg(target_os = "macos")]
            _find: find::Shortcut::new(&view, self.sender.clone()),
            host: w.window_handle().window_id(),
            view: Rc::new(view),
            bounds,
            visible: true,
            zoom: 100,
            _life: life,
            #[cfg(target_os = "linux")]
            x_parent: relocate::xid(w),
            #[cfg(target_os = "linux")]
            offscreen,
        })
    }
    fn place(&self, bounds: [i32; 4], w: &Window, cx: &App) {
        if self.failed.get() {
            return;
        }
        if bounds[2] <= 0 || bounds[3] <= 0 {
            self.hide();
            return;
        }
        let mut slot = self.native.borrow_mut();
        if slot.is_none() {
            *slot = self.mount(bounds, w, cx);
        }
        let Some(child) = slot.as_mut() else {
            self.failed.set(true);
            let _ = self.sender.try_send(Signal::Fallback(self.html.clone()));
            return;
        };
        // A final paint of the previous host may already be queued.
        if child.host != w.window_handle().window_id() {
            return;
        }
        #[cfg(target_os = "linux")]
        if let Some(frame) = &child.offscreen {
            frame.resize(bounds, w.scale_factor(), &child.view);
            child.bounds = bounds;
            if !child.visible && child.view.set_visible(true).is_ok() {
                child.visible = true;
            }
            return;
        }
        let zoom = crate::web::WEB_ZOOM.get();
        if zoom != child.zoom && child.view.zoom(f64::from(zoom) / 100.).is_ok() {
            child.zoom = zoom;
        }
        if bounds != child.bounds && child.view.set_bounds(rect(bounds)).is_ok() {
            child.bounds = bounds;
        }
        if !child.visible && child.view.set_visible(true).is_ok() {
            child.visible = true;
        }
    }
    pub(in crate::web) fn element(self: &Rc<Self>) -> impl IntoElement + use<> {
        let weak = Rc::downgrade(self);
        let canvas = canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                let Some(surface) = weak.upgrade() else {
                    return;
                };
                let scale = |v: gpui::Pixels| (f32::from(v) * w.scale_factor()).round() as i32;
                let x = scale(bounds.left());
                let y = scale(bounds.top());
                surface.place(
                    [x, y, scale(bounds.right()) - x, scale(bounds.bottom()) - y],
                    w,
                    cx,
                );
                #[cfg(target_os = "linux")]
                if let Some(child) = surface.native.borrow().as_ref()
                    && let Some(frame) = &child.offscreen
                {
                    frame.paint(bounds, w, cx);
                }
            },
        )
        .flex_1()
        .min_h_0()
        .w_full();
        #[cfg(target_os = "linux")]
        let canvas = offscreen::interactive(self, canvas);
        canvas
    }
}
