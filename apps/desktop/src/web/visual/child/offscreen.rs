//! Wayland does not allow reparenting a GTK window into a GPUI surface.
//! Keep the native WebKit layout and composite damaged frames in the tab.
use super::{Signal, Surface};
use gpui::{
    App, Bounds, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Point,
    RenderImage, Styled, Window, div, px,
};
use gtk::prelude::{GtkWindowExt, OffscreenWindowExt, WidgetExt};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

pub(super) struct Frame {
    pub(super) host: gtk::OffscreenWindow,
    dirty: Rc<Cell<bool>>,
    image: RefCell<Option<Arc<RenderImage>>>,
    bounds: Cell<Bounds<Pixels>>,
    viewport: Cell<(i32, i32)>,
    zoom: Cell<f64>,
    down: Cell<Option<(i32, i32)>>,
}

impl Drop for Frame {
    fn drop(&mut self) {
        self.host.close();
    }
}

impl Frame {
    pub(super) fn new(bounds: [i32; 4], tx: async_channel::Sender<Signal>) -> Self {
        let host = gtk::OffscreenWindow::new();
        let dirty = Rc::new(Cell::new(true));
        let invalidate = dirty.clone();
        host.connect_damage_event(move |_, _| {
            if !invalidate.replace(true) {
                let _ = tx.try_send(Signal::Paint);
            }
            false
        });
        host.set_default_size(bounds[2].clamp(1, 4096), bounds[3].clamp(1, 4096));
        Self {
            host,
            dirty,
            image: Default::default(),
            bounds: Default::default(),
            viewport: Default::default(),
            zoom: Cell::new(1.),
            down: Cell::new(None),
        }
    }

    pub(super) fn show(&self) {
        self.host.show_all();
    }

    pub(super) fn resize(&self, bounds: [i32; 4], scale: f32, view: &wry::WebView) {
        let gtk_scale = f64::from(self.host.scale_factor().max(1));
        let width = f64::from(bounds[2]);
        let height = f64::from(bounds[3]);
        let factor = (4096. / width.max(height)).min(1.) / gtk_scale;
        let viewport = (
            (width * factor).round().max(1.) as i32,
            (height * factor).round().max(1.) as i32,
        );
        if self.viewport.replace(viewport) != viewport {
            self.host.resize(viewport.0, viewport.1);
        }
        let zoom = f64::from(scale) * factor;
        if self.zoom.get() != zoom && view.zoom(zoom).is_ok() {
            self.zoom.set(zoom);
        }
    }

    fn capture(&self) -> Option<Arc<RenderImage>> {
        let frame = self.host.pixbuf()?;
        let (width, height) = (frame.width() as usize, frame.height() as usize);
        let channels = frame.n_channels() as usize;
        if !(1..=4096).contains(&width)
            || !(1..=4096).contains(&height)
            || !matches!(channels, 3 | 4)
        {
            return None;
        }
        let bytes = frame.read_pixel_bytes();
        let stride = frame.rowstride() as usize;
        let mut data = Vec::with_capacity(width * height * 4);
        for row in 0..height {
            let start = row * stride;
            for pixel in bytes
                .get(start..start + width * channels)?
                .chunks_exact(channels)
            {
                data.extend_from_slice(&[
                    pixel[2],
                    pixel[1],
                    pixel[0],
                    pixel.get(3).copied().unwrap_or(255),
                ]);
            }
        }
        let buffer = image::RgbaImage::from_raw(width as u32, height as u32, data)?;
        Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
    }

    pub(super) fn paint(&self, bounds: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
        self.bounds.set(bounds);
        if self.dirty.replace(false)
            && let Some(image) = self.capture()
            && let Some(old) = self.image.borrow_mut().replace(image)
        {
            cx.drop_image(old, Some(w));
        }
        if let Some(image) = self.image.borrow().clone() {
            let _ = w.paint_image(bounds, bounds, Default::default(), image, 0, false);
        }
    }

    fn input(&self, view: &wry::WebView, event: Input) {
        let local = |position: Point<Pixels>| {
            let delta = position - self.bounds.get().origin;
            (
                f32::from(delta.x).round() as i32,
                f32::from(delta.y).round() as i32,
            )
        };
        // Only integers derived from pointer input enter these fixed host
        // expressions. The document cannot supply script or a command.
        let script = match event {
            Input::Scroll(by) => {
                let x = -f32::from(by.x).round() as i32;
                let y = -f32::from(by.y).round() as i32;
                format!("window.scrollBy({x},{y})")
            }
            Input::Down(pos) => {
                self.down.set(Some(local(pos)));
                "getSelection().removeAllRanges()".into()
            }
            Input::Drag(pos) | Input::Up(pos) => {
                let Some((a, b)) = self.down.get() else {
                    return;
                };
                let (x, y) = local(pos);
                let up = matches!(event, Input::Up(_));
                if up {
                    self.down.set(None);
                }
                if x.abs_diff(a) <= 3 && y.abs_diff(b) <= 3 {
                    if !up {
                        return;
                    }
                    format!("document.elementFromPoint({x},{y})?.closest('a,summary')?.click()")
                } else {
                    format!(
                        "(()=>{{const a=document.caretRangeFromPoint({a},{b}),b=document.caretRangeFromPoint({x},{y});if(a&&b)getSelection().setBaseAndExtent(a.startContainer,a.startOffset,b.startContainer,b.startOffset)}})()"
                    )
                }
            }
            Input::Cancel => {
                self.down.set(None);
                return;
            }
        };
        let _ = view.evaluate_script(&script);
    }
}

#[derive(Clone, Copy)]
enum Input {
    Scroll(Point<Pixels>),
    Down(Point<Pixels>),
    Drag(Point<Pixels>),
    Up(Point<Pixels>),
    Cancel,
}

pub(super) fn interactive<T: IntoElement>(
    surface: &Rc<Surface>,
    canvas: T,
) -> impl IntoElement + use<T> {
    let weak = Rc::downgrade(surface);
    let send = move |event| {
        if let Some(surface) = weak.upgrade()
            && let Some(child) = surface.native.borrow().as_ref()
            && child.visible
            && let Some(frame) = &child.offscreen
        {
            frame.input(&child.view, event);
        }
    };
    let scroll = send.clone();
    let down = send.clone();
    let drag = send.clone();
    let up = send.clone();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(canvas)
        .on_scroll(move |e, _, _| scroll(Input::Scroll(e.delta.pixel_delta(px(36.)))))
        .on_mouse_down(MouseButton::Left, move |e, _, _| {
            down(Input::Down(e.position))
        })
        .on_mouse_move(move |e, _, _| {
            if e.pressed_button == Some(MouseButton::Left) {
                drag(Input::Drag(e.position))
            }
        })
        .on_mouse_up(MouseButton::Left, move |e, _, _| up(Input::Up(e.position)))
        .on_mouse_up_out(MouseButton::Left, move |_, _, _| send(Input::Cancel))
}
