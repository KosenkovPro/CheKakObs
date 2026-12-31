use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Step {
    Scroll(f32),
    Turn(u32),
    Boundary,
}

fn step(
    page: u32,
    count: u32,
    top: f32,
    limit: f32,
    height: f32,
    back: bool,
    screen: bool,
) -> Step {
    let top = top.clamp(0., limit);
    let distance = if screen {
        height * 0.9
    } else {
        40_f32.min(height * 0.9)
    };
    let next = if back { top - distance } else { top + distance }.clamp(0., limit);
    if next != top {
        Step::Scroll(next)
    } else if back && page > 1 {
        Step::Turn(page - 1)
    } else if !back && page < count {
        Step::Turn(page + 1)
    } else {
        Step::Boundary
    }
}

impl Pdf {
    // Keyboard and agent navigation must both wait for layout after zoom,
    // a page change or a sidebar resize.
    pub(super) fn measured_page(&self, t: &PdfTarget) -> Option<(Size<Pixels>, Size<Pixels>)> {
        let p = self.get(t)?;
        if self.reveal_mark.get()
            || self
                .arrival
                .get()
                .is_some_and(|(page, _, _)| page == t.page)
        {
            return None;
        }
        let view = self.scroll.bounds().size;
        let sheet = self.scroll.bounds_for_item(0)?.size;
        if view.width <= px(0.) || view.height <= px(0.) {
            return None;
        }
        let expected = match self.zoom {
            vault::PdfState::FIT_WIDTH => size(
                view.width,
                view.width * (p.height as f32 / p.width.max(1) as f32),
            ),
            0 => view,
            code => {
                let scale = Self::zoom_scale(code);
                size(px(p.width as f32 * scale), px(p.height as f32 * scale))
            }
        };
        if (sheet.width - expected.width).abs() > px(1.)
            || (sheet.height - expected.height).abs() > px(1.)
        {
            return None;
        }
        Some((view, sheet))
    }

    pub(super) fn reading_step(&self, back: bool, screen: bool) -> Option<Step> {
        let t = self.active.as_ref()?;
        let (view, _) = self.measured_page(t)?;
        let limit = f32::from(self.scroll.max_offset().y).max(0.);
        Some(step(
            t.page,
            self.page_count(t)?,
            -f32::from(self.scroll.offset().y),
            limit,
            f32::from(view.height),
            back,
            screen,
        ))
    }

    // Only the destination knows its final height. Apply this once, before
    // search or annotation overlays can request a more specific position.
    pub(super) fn land_on_page(&self, page: u32) -> impl IntoElement + use<> {
        let pending = self.arrival.clone();
        let scroll = self.scroll.clone();
        canvas(
            move |paper, w, _| {
                let Some((target, x, bottom)) = pending.get() else {
                    return;
                };
                let view = scroll.bounds().size;
                if target != page || view.width <= px(0.) || view.height <= px(0.) {
                    return;
                }
                pending.set(None);
                let max_x = (paper.size.width - view.width).max(px(0.));
                let max_y = (paper.size.height - view.height).max(px(0.));
                let next = point(
                    x.clamp(-max_x, px(0.)),
                    if bottom { -max_y } else { px(0.) },
                );
                if next != scroll.offset() {
                    scroll.set_offset(next);
                    w.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_until_edge_then_change_page() {
        let read = |y, back, screen| step(2, 3, y, 500., 400., back, screen);
        assert_eq!(read(0., false, true), Step::Scroll(360.));
        assert_eq!(read(360., false, true), Step::Scroll(500.));
        assert_eq!(read(500., false, true), Step::Turn(3));
        assert_eq!(read(500., true, false), Step::Scroll(460.));
        assert_eq!(read(5., true, false), Step::Scroll(0.));
        assert_eq!(read(0., true, false), Step::Turn(1));
        assert_eq!(step(1, 3, 0., 0., 400., false, false), Step::Turn(2));
        assert_eq!(step(1, 3, 0., 0., 400., true, true), Step::Boundary);
        assert_eq!(step(3, 3, 500., 500., 400., false, true), Step::Boundary);
    }
}
