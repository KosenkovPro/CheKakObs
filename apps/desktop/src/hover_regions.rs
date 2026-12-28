use super::*;

// A logical row may occupy several disjoint fragments. Use actual painted
// rectangles so that empty space between fragments never counts as a cell.
#[derive(Default)]
pub(crate) struct Rows {
    regions: Vec<(usize, Bounds<Pixels>)>,
}

pub(crate) fn surface(
    light: bool,
    tasks: bool,
    bounds: Bounds<Pixels>,
    w: &mut Window,
) -> Option<HitboxId> {
    let hover_enabled = [
        "--table-row-background-hover",
        "--table-row-alt-background-hover",
        "--table-header-background-hover",
    ]
    .iter()
    .any(|key| colors::get(light, key).is_some());
    (tasks || hover_enabled).then(|| w.insert_hitbox(bounds, HitboxBehavior::Normal).id)
}

impl Rows {
    pub fn add(&mut self, row: usize, rect: Bounds<Pixels>) {
        if rect.size.width > px(0.) && rect.size.height > px(0.) {
            self.regions.push((row, rect));
        }
    }

    fn at(&self, point: Point<Pixels>) -> Option<usize> {
        self.regions
            .iter()
            .find(|(_, area)| area.contains(&point))
            .map(|(row, _)| *row)
    }

    pub fn watch(self, surface: Option<HitboxId>, w: &mut Window) -> Option<usize> {
        if self.regions.is_empty() {
            return None;
        }
        let surface = surface?;
        let over = move |window: &Window| window.is_window_hovered() && surface.is_hovered(window);
        let current = if over(w) {
            self.at(w.mouse_position())
        } else {
            None
        };
        w.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, _| {
            if phase.capture() && over(window).then(|| self.at(ev.position)).flatten() != current {
                window.refresh();
            }
        });
        if current.is_some() {
            w.on_mouse_event(|_: &gpui::MouseExitEvent, phase, window, _| {
                if phase.capture() {
                    window.refresh();
                }
            });
        }
        current
    }
}
