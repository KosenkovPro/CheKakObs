use super::*;
use vault::Placement;

// A drag leaving the client area is still private to the workspace.
// Returning to an existing window is handled first by tabs::outside.
pub(super) fn outside(local: Point<Pixels>, w: &mut Window, cx: &mut App) {
    if active::<DragTab>(w, cx) {
        detach::<DragTab>(local, w, cx, |d, s, at, w, cx| {
            if let Some((_, path)) = d.grid_origin(s) {
                s.tear_note(&path, at, w, cx)
            }
        });
    } else if active::<file_tabs::Drag>(w, cx) {
        detach::<file_tabs::Drag>(local, w, cx, |d, s, at, w, cx| {
            if let Some((other, path)) = d.grid_origin(s) {
                let group = Arc::downgrade(&s.main_links[other as usize].group);
                s.detach_from_strip(path, group, Some(at), w, cx);
            }
        });
    } else if active::<empty_tabs::EmptyDrag>(w, cx) {
        detach::<empty_tabs::EmptyDrag>(local, w, cx, |d, s, at, w, cx| {
            let Some((other, i)) = d.grid_origin(s) else {
                return;
            };
            if other {
                let side = s.split.as_ref().map(|p| p.state.second_active);
                s.activate_other_empty(Some(i), w, cx);
                if s.split.as_ref().map(|p| p.state.second_active) == side {
                    return;
                }
            } else {
                s.show_empty(Some(i), w, cx);
            }
            if s.empty_index() == Some(i) {
                s.detach_group(vec![], Some(at), Default::default(), w, cx);
            }
        });
    } else if active::<grid::BranchDrag>(w, cx) {
        detach::<grid::BranchDrag>(local, w, cx, grid::BranchDrag::tear);
    }
}
impl Desk {
    pub(crate) fn tear_note(
        &mut self,
        path: &str,
        at: &Placement,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(t) = self.tabs.iter().find(|t| t.n.path == path) {
            self.detach_editor(t.e.entity_id(), Some(at), w, cx);
        }
    }
}

#[cfg(windows)]
fn drop_placement(w: &Window, local: Point<Pixels>, cx: &App) -> Option<Placement> {
    let physical = hit::screen_position(w, local)?;
    crate::placement::drop_placement(physical, cx)
}

#[cfg(not(windows))]
fn drop_placement(w: &Window, local: Point<Pixels>, cx: &App) -> Option<Placement> {
    #[cfg(target_os = "macos")]
    let (id, screen) = {
        let at = hit::screen_position(w, local)?;
        gpui_platform_macos::appkit_display_point(at.x, at.y)?
    };
    #[cfg(not(target_os = "macos"))]
    let (id, screen) = {
        #[cfg(target_os = "linux")]
        let local = local.map(|v| v * gpui_platform_linux::interface_zoom_factor());
        let screen = w.bounds().origin + local;
        #[cfg(target_os = "linux")]
        let compositor_local = {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            matches!(
                HasWindowHandle::window_handle(w).ok()?.as_raw(),
                RawWindowHandle::Wayland(_)
            )
        };
        #[cfg(not(target_os = "linux"))]
        let compositor_local = false;
        let display = if compositor_local {
            w.display(cx)
        } else {
            cx.displays()
                .into_iter()
                .find(|d| d.bounds().contains(&screen))
                .or_else(|| w.display(cx))
        }?;
        (display.id(), screen)
    };
    let screens = crate::placement::screens(Some(id), cx);
    let display = screens.iter().find(|s| s.allowed && s.id == id)?;
    let offset = screen - display.work.origin;
    Some(Placement {
        display: display.uuid.clone(),
        offset: [offset.x - px(80.), offset.y - px(18.)].map(|v| f32::from(v).round() as i32),
        size: [740, 600],
        maximized: false,
    })
}

fn detach<T: Clone + 'static>(
    local: Point<Pixels>,
    w: &mut Window,
    cx: &mut App,
    apply: impl FnOnce(&T, &mut Desk, &Placement, &mut Window, &mut Context<Desk>) + 'static,
) {
    let session = cx.global::<DragSession<T>>();
    let owner = session.owner;
    if owner.window_id() != session.source.window_id() {
        return;
    }
    let Some(preview) = session.preview.upgrade() else {
        return;
    };
    let d = preview.read(cx).clone();
    let desk = session.desk.clone();
    let Some(at) = drop_placement(w, local, cx) else {
        cx.stop_active_drag(w);
        cx.stop_propagation();
        return;
    };
    cx.stop_active_drag(w);
    cx.stop_propagation();
    cx.defer(move |cx| {
        let _ = owner.update(cx, |_, w, cx| {
            let _ = desk.update(cx, |s, cx| {
                if s.review.is_none()
                    && s.move_progress.is_none()
                    && !s.tabs.iter().any(|t| t.e.read(cx).is_composing())
                {
                    apply(&d, s, &at, w, cx);
                    cx.notify();
                }
            });
        });
    });
}
