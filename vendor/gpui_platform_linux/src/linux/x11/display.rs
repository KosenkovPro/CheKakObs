//! CheKakObs: distinguish RandR monitors sharing a single X screen. XCB
//! handles and visuals still need the root index, never a monitor identifier.
use gpui::{Bounds, DisplayId, Pixels, PlatformDisplay, bounds, point, px, size};
use std::{cell::RefCell, rc::Rc};
use uuid::Uuid;
use x11rb::{
    connection::Connection as _,
    protocol::{
        randr::{ConnectionExt as _, NotifyMask},
        xproto::{AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask},
    },
    xcb_ffi::XCBConnection,
};

#[derive(Debug)]
pub(crate) struct X11Display {
    root: usize,
    id: DisplayId,
    primary: bool,
    bounds: Bounds<Pixels>,
    work: Bounds<Pixels>,
    uuid: Uuid,
}

#[derive(Clone)]
pub(crate) struct X11Screens {
    monitors: Rc<RefCell<Vec<Rc<X11Display>>>>,
    main: usize,
    randr: bool,
    work: u32,
    desktop: u32,
}

impl X11Screens {
    pub fn new(xcb: &XCBConnection, scale: f32, main: usize) -> Self {
        let atom = |name: &[u8]| {
            xcb.intern_atom(false, name)
                .ok()?
                .reply()
                .ok()
                .map(|r| r.atom)
        };
        let randr = xcb
            .randr_query_version(1, 6)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|v| (v.major_version, v.minor_version) >= (1, 5));
        let result = Self {
            monitors: Default::default(),
            main,
            randr,
            work: atom(b"_NET_WORKAREA").unwrap_or(0),
            desktop: atom(b"_NET_CURRENT_DESKTOP").unwrap_or(0),
        };
        for screen in &xcb.setup().roots {
            if randr
                && let Ok(cookie) = xcb.randr_select_input(
                    screen.root,
                    NotifyMask::SCREEN_CHANGE
                        | NotifyMask::OUTPUT_CHANGE
                        | NotifyMask::CRTC_CHANGE
                        | NotifyMask::RESOURCE_CHANGE,
                )
            {
                let _ = cookie.check();
            }
            if let Ok(cookie) = xcb.get_window_attributes(screen.root)
                && let Ok(attrs) = cookie.reply()
            {
                let mask = attrs.your_event_mask | EventMask::PROPERTY_CHANGE;
                if let Ok(cookie) = xcb.change_window_attributes(
                    screen.root,
                    &ChangeWindowAttributesAux::new().event_mask(mask),
                ) {
                    let _ = cookie.check();
                }
            }
        }
        result.refresh(xcb, scale);
        result
    }

    pub fn observes(&self, xcb: &XCBConnection, window: u32, atom: u32) -> bool {
        (atom == self.work || atom == self.desktop)
            && xcb.setup().roots.iter().any(|s| s.root == window)
    }

    fn work_area(&self, xcb: &XCBConnection, root: u32, scale: f32) -> Option<Bounds<Pixels>> {
        let read = |atom, offset, len| {
            let reply = xcb
                .get_property(false, root, atom, AtomEnum::CARDINAL, offset, len)
                .ok()?
                .reply()
                .ok()?;
            Some(reply.value32()?.collect::<Vec<_>>())
        };
        let current = read(self.desktop, 0, 1)
            .and_then(|v| v.first().copied())
            .unwrap_or_default();
        let data = read(self.work, current.checked_mul(4)?, 4)?;
        let [x, y, w, h] = data.as_slice() else {
            return None;
        };
        if *w == 0 || *h == 0 {
            return None;
        }
        Some(bounds(
            point(px(*x as i32 as f32 / scale), px(*y as i32 as f32 / scale)),
            size(px(*w as f32 / scale), px(*h as f32 / scale)),
        ))
    }

    pub fn refresh(&self, xcb: &XCBConnection, scale: f32) {
        let mut next = Vec::new();
        for (root, screen) in xcb.setup().roots.iter().enumerate() {
            let work = self.work_area(xcb, screen.root, scale);
            let mut add = |id: u32, primary: bool, rect: Bounds<Pixels>, name: &[u8]| {
                let work = work
                    .map(|w| rect.intersect(&w))
                    .filter(|b| b.size.width > px(0.) && b.size.height > px(0.))
                    .unwrap_or(rect);
                let mut identity = format!("gpui-x11-{root}/").into_bytes();
                identity.extend_from_slice(name);
                next.push(Rc::new(X11Display {
                    root,
                    id: DisplayId::new((u64::from(id) << 32) | root as u64),
                    primary,
                    bounds: rect,
                    work,
                    uuid: Uuid::new_v5(&Uuid::NAMESPACE_DNS, &identity),
                }));
            };
            let mut found = false;
            if self.randr
                && let Ok(cookie) = xcb.randr_get_monitors(screen.root, true)
                && let Ok(reply) = cookie.reply()
            {
                for m in reply.monitors {
                    if m.width == 0 || m.height == 0 || m.name == 0 {
                        continue;
                    }
                    let name = xcb
                        .get_atom_name(m.name)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .map(|r| r.name)
                        .unwrap_or_else(|| m.name.to_string().into_bytes());
                    let rect = bounds(
                        point(px(f32::from(m.x) / scale), px(f32::from(m.y) / scale)),
                        size(
                            px(f32::from(m.width) / scale),
                            px(f32::from(m.height) / scale),
                        ),
                    );
                    add(m.name, m.primary, rect, &name);
                    found = true;
                }
            }
            if !found {
                let (w, h) = xcb
                    .get_geometry(screen.root)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|g| (g.width, g.height))
                    .unwrap_or((screen.width_in_pixels, screen.height_in_pixels));
                add(
                    0,
                    true,
                    bounds(
                        Default::default(),
                        size(px(f32::from(w) / scale), px(f32::from(h) / scale)),
                    ),
                    b"root",
                );
            }
        }
        self.monitors.replace(next);
    }
    pub fn all(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        self.monitors
            .borrow()
            .iter()
            .map(|d| d.clone() as Rc<dyn PlatformDisplay>)
            .collect()
    }
    pub fn primary(&self) -> Option<Rc<dyn PlatformDisplay>> {
        let monitors = self.monitors.borrow();
        let mut candidates = monitors.iter().filter(|d| d.root == self.main);
        let primary = candidates.clone().find(|d| d.primary).or_else(|| {
            // Don't guess which screen is safe when running a second-display session.
            if std::env::var_os("CK_SECOND").is_some() {
                None
            } else {
                candidates.next()
            }
        })?;
        Some(primary.clone())
    }

    /// Keep a reachable section of the title bar on a live output. This is
    /// only used after a layout change, never while dragging a window.
    pub fn rescue(&self, root: usize, rect: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        let second = std::env::var_os("CK_SECOND").is_some();
        let primary = self.primary().map(|s| s.id());
        let monitors = self.monitors.borrow();
        let candidates = monitors
            .iter()
            .filter(|d| d.root == root && (!second || primary.is_some_and(|id| id != d.id)));
        if candidates.clone().any(|d| {
            let overlap = d.work.intersect(&rect);
            overlap.size.width >= rect.size.width.min(px(112.))
                && rect.top() >= d.work.top() - px(4.)
                && rect.top() + px(24.) <= d.work.bottom()
        }) {
            return None;
        }
        let target = candidates
            .max_by_key(|d| {
                let overlap = d.work.intersect(&rect);
                let area =
                    f32::from(overlap.size.width).max(0.) * f32::from(overlap.size.height).max(0.);
                (area as u64, d.primary)
            })?
            .work;
        let axis = |pos: Pixels, span: Pixels, size: Pixels, margin: f32| {
            let available = f32::from(span).max(1.);
            let extent = f32::from(size).clamp(1., (available - 2. * margin).max(1.));
            (pos + px((available - extent) / 2.), px(extent))
        };
        let (x, w) = axis(target.left(), target.size.width, rect.size.width, 8.);
        let (y, h) = axis(target.top(), target.size.height, rect.size.height, 28.);
        Some(bounds(point(x, y), size(w, h)))
    }
    pub fn root_for(&self, id: Option<DisplayId>) -> usize {
        self.monitors
            .borrow()
            .iter()
            .find(|d| Some(d.id) == id)
            .map_or(self.main, |d| d.root)
    }
    pub fn at(&self, root: usize, rect: Bounds<Pixels>) -> Option<Rc<dyn PlatformDisplay>> {
        self.monitors
            .borrow()
            .iter()
            .filter(|d| d.root == root)
            .max_by_key(|d| {
                let overlap = d.bounds.intersect(&rect);
                let area =
                    f32::from(overlap.size.width).max(0.) * f32::from(overlap.size.height).max(0.);
                (area as u64, d.primary)
            })
            .map(|d| d.clone() as Rc<dyn PlatformDisplay>)
    }
}

impl PlatformDisplay for X11Display {
    fn refresh_interval(&self) -> Option<std::time::Duration> {
        None
    }
    fn id(&self) -> DisplayId {
        self.id
    }
    fn uuid(&self) -> anyhow::Result<Uuid> {
        Ok(self.uuid)
    }
    fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }
    fn visible_bounds(&self) -> Bounds<Pixels> {
        self.work
    }
}
