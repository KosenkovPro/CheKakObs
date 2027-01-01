//! Shared GPUI platform boundary for Linux and macOS. Leave compositor
//! geometry and drawable resolution in native units, including saved bounds.
use gpui::{
    Bounds, DispatchEventResult, FileDropEvent, ForegroundExecutor, Pixels, PlatformInput, Point,
    ScrollDelta, Size,
};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

type Resize = Box<dyn FnMut(Size<Pixels>, f32)>;
struct Client {
    size: Cell<Size<Pixels>>,
    scale: Cell<f32>,
    callback: RefCell<Resize>,
}

thread_local! {
    static ZOOM: Cell<u16> = const { Cell::new(100) };
    static PENDING: Cell<Option<u16>> = const { Cell::new(None) };
    static CLIENTS: RefCell<Vec<Weak<Client>>> = const { RefCell::new(Vec::new()) };
}

pub fn factor() -> f32 {
    f32::from(ZOOM.get()) / 100.
}

pub fn set_interface_zoom(percent: u16, ui: &ForegroundExecutor) {
    if !(80..=150).contains(&percent) || PENDING.get().unwrap_or(ZOOM.get()) == percent {
        return;
    }
    if PENDING.replace(Some(percent)).is_some() {
        return;
    }
    // A resize callback enters the app. Never call it inside render.
    ui.spawn(async {
        let Some(next) = PENDING.take() else { return };
        if ZOOM.replace(next) == next {
            return;
        }
        let clients = CLIENTS.with(|list| {
            list.borrow()
                .iter()
                .filter_map(Weak::upgrade)
                .collect::<Vec<_>>()
        });
        for client in clients {
            client.notify();
        }
    })
    .detach();
}

impl Client {
    fn notify(&self) {
        (self.callback.borrow_mut())(logical_size(self.size.get()), self.scale.get() * factor());
    }
}

pub(super) fn resize(size: Size<Pixels>, scale: f32, callback: Resize) -> Resize {
    let client = Rc::new(Client {
        size: Cell::new(size),
        scale: Cell::new(scale),
        callback: RefCell::new(callback),
    });
    CLIENTS.with(|list| {
        let mut list = list.borrow_mut();
        list.retain(|entry| entry.strong_count() != 0);
        list.push(Rc::downgrade(&client));
    });
    Box::new(move |size, scale| {
        client.size.set(size);
        client.scale.set(scale);
        client.notify();
    })
}

pub(super) fn logical_size(size: Size<Pixels>) -> Size<Pixels> {
    size.map(|p| p * factor().recip())
}
pub(super) fn logical(point: Point<Pixels>) -> Point<Pixels> {
    point.map(|p| p * factor().recip())
}
pub(super) fn native(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    bounds.map(|p| p * factor())
}

type Input = Box<dyn FnMut(PlatformInput) -> DispatchEventResult>;
pub(super) fn input(mut callback: Input) -> Input {
    Box::new(move |mut event| {
        use PlatformInput::*;
        match &mut event {
            MouseDown(e) => e.position = logical(e.position),
            MouseUp(e) => e.position = logical(e.position),
            MousePressure(e) => e.position = logical(e.position),
            MouseMove(e) => e.position = logical(e.position),
            MouseExited(e) => e.position = logical(e.position),
            Scroll(e) => {
                e.position = logical(e.position);
                if let ScrollDelta::Pixels(delta) = &mut e.delta {
                    *delta = logical(*delta);
                }
            }
            Pinch(e) => e.position = logical(e.position),
            LongPress(e) => {
                e.position = logical(e.position);
                e.start_position = logical(e.start_position);
            }
            TouchDrag(e) => {
                e.position = logical(e.position);
                e.start_position = logical(e.start_position);
            }
            BackGesture(e) => e.start_position = logical(e.start_position),
            Touch(e) => {
                e.position = logical(e.position);
                e.predicted_position = e.predicted_position.map(logical);
            }
            FileDrop(
                FileDropEvent::Entered { position, .. }
                | FileDropEvent::Pending { position }
                | FileDropEvent::Submit { position },
            ) => *position = logical(*position),
            _ => {}
        }
        callback(event)
    })
}
