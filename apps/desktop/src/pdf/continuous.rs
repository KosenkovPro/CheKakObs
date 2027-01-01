//! Keep the top page as the document anchor. Rebase the scroll offset when a
//! sheet leaves the viewport, so a long document never needs a giant texture
//! or a height estimate for every page.
use super::*;

const GAP: f32 = 12.;

impl Pdf {
    pub(super) fn continuous(&self) -> bool {
        self.active.as_ref().is_some_and(|t| {
            self.tabs
                .iter()
                .any(|tab| tab.path == t.path && tab.continuous)
        })
    }

    pub(super) fn queue_neighbors(&self, keys: &mut Vec<Key>, deltas: &[i32]) {
        if !self.continuous() {
            return;
        }
        let Some(t) = &self.active else { return };
        let Some(count) = self.page_count(t) else {
            return;
        };
        let view = self.scroll.bounds().size;
        let mut after = px(0.);
        for &delta in deltas {
            // One page either side suffices for most views. Only expand the
            // forward queue if short pages can actually share the viewport.
            if delta > 1 {
                let Some(previous) = t
                    .page
                    .checked_add_signed(delta - 1)
                    .and_then(|n| self.neighbor(t, n))
                else {
                    break;
                };
                after += self.extent(previous, view).height + px(GAP);
                if after >= view.height {
                    break;
                }
            }
            if keys.len() >= PAGE_LIMIT {
                break;
            }
            if let Some(page) = t.page.checked_add_signed(delta)
                && (1..=count).contains(&page)
            {
                let k = (t.path.clone(), page, false);
                if !keys.contains(&k) {
                    keys.push(k);
                }
            }
        }
    }

    pub(super) fn neighbor(&self, t: &PdfTarget, page: u32) -> Option<&Page> {
        let anchor = self.cache.get(&key(t))?;
        let sibling = self.cache.get(&(t.path.clone(), page, false))?;
        if anchor.stamp != sibling.stamp {
            return None;
        }
        sibling.result.as_ref().ok()
    }

    pub(super) fn extent(&self, p: &Page, view: Size<Pixels>) -> Size<Pixels> {
        match self.zoom {
            0 => view,
            vault::PdfState::FIT_HEIGHT => size(
                view.height * (p.width as f32 / p.height.max(1) as f32),
                view.height,
            ),
            vault::PdfState::FIT_WIDTH => size(
                view.width,
                view.width * (p.height as f32 / p.width.max(1) as f32),
            ),
            code => {
                let scale = Self::zoom_scale(code);
                size(px(p.width as f32 * scale), px(p.height as f32 * scale))
            }
        }
    }

    pub(super) fn visible_sheets(&self, t: &PdfTarget) -> (Vec<serde_json::Value>, [f32; 4]) {
        let view = self.scroll.bounds().size;
        let mut y = self.scroll.offset().y;
        let mut out = Vec::new();
        let mut anchor = [0.; 4];
        for n in 0..PAGE_LIMIT as u32 {
            if (n > 0 && !self.continuous()) || y >= view.height {
                break;
            }
            let Some(number) = t.page.checked_add(n) else {
                break;
            };
            let Some(p) = self.neighbor(t, number) else {
                break;
            };
            let sheet = self.extent(p, view);
            let mut x = self.scroll.offset().x;
            let mut top = y;
            let mut image = sheet;
            if self.zoom == 0 {
                let scale = (view.width / px(p.width.max(1) as f32))
                    .min(view.height / px(p.height.max(1) as f32));
                image = size(px(p.width as f32 * scale), px(p.height as f32 * scale));
                x += (view.width - image.width) * 0.5;
                top += (view.height - image.height) * 0.5;
            }
            if image.width > px(0.)
                && image.height > px(0.)
                && x + image.width > px(0.)
                && top + image.height > px(0.)
                && top < view.height
            {
                let rect = [
                    -x / image.width,
                    -top / image.height,
                    (view.width - x) / image.width,
                    (view.height - top) / image.height,
                ]
                .map(|r| r.clamp(0., 1.));
                if n == 0 {
                    anchor = rect;
                }
                out.push(serde_json::json!({"page":number,"visiblePageRect":rect,"origin":[f32::from(x),f32::from(top)],"size":[f32::from(image.width),f32::from(image.height)]}));
            }
            y += sheet.height + px(GAP);
        }
        (out, anchor)
    }

    // Map an anchor in the viewport to the raster under it. A page below
    // the active one can have a different width, orientation and fit scale.
    pub(super) fn stack_anchor(
        &self,
        at: Point<Pixels>,
        new_scale: f32,
    ) -> Option<(Point<Pixels>, f32)> {
        let t = self.active.as_ref()?;
        let view = self.scroll.bounds().size;
        let old = self.scroll.offset();
        let mut y = old.y;
        let mut prefix = px(0.);
        for n in 0..PAGE_LIMIT as u32 {
            let p = self.neighbor(t, t.page.checked_add(n)?)?;
            let sheet = self.extent(p, view);
            if at.y <= y + sheet.height {
                let actual = self.effective_scale(p);
                if actual <= 0. {
                    return None;
                }
                let mut start = point(old.x, y);
                if self.zoom == 0 {
                    start.x += (view.width - px(p.width as f32 * actual)) * 0.5;
                    start.y += (view.height - px(p.height as f32 * actual)) * 0.5;
                }
                let x = (f32::from(at.x - start.x) / actual).clamp(0., p.width as f32);
                let top = (f32::from(at.y - start.y) / actual).clamp(0., p.height as f32);
                let dest = point(
                    at.x - px(x * new_scale),
                    at.y - prefix - px(top * new_scale),
                );
                return Some((dest - old, actual));
            }
            y += sheet.height + px(GAP);
            prefix += px(p.height as f32 * new_scale + GAP);
        }
        None
    }

    pub(super) fn page_limits(&self, t: &PdfTarget) -> Point<Pixels> {
        if self.continuous()
            && let Some(p) = self.get(t)
        {
            let view = self.scroll.bounds().size;
            let sheet = self.extent(p, view);
            let y = if t.page < p.count {
                sheet.height
            } else {
                (sheet.height - view.height).max(px(0.))
            };
            return point((sheet.width - view.width).max(px(0.)), y);
        }
        self.scroll.max_offset()
    }

    pub(super) fn clamp_single_page(&self) {
        let Some(t) = &self.active else { return };
        let Some(page) = self.get(t) else { return };
        let view = self.scroll.bounds().size;
        let sheet = self.extent(page, view);
        let old = self.scroll.offset();
        self.scroll.set_offset(point(
            old.x.clamp((view.width - sheet.width).min(px(0.)), px(0.)),
            old.y
                .clamp((view.height - sheet.height).min(px(0.)), px(0.)),
        ));
    }

    // Negative delta is forward, just as in GPUI's native scroll handle.
    pub(super) fn scroll_pages(&mut self, delta: Point<Pixels>) -> bool {
        let Some(t) = &self.active else { return false };
        let view = self.scroll.bounds().size;
        if !self.continuous()
            || self.arrival.get().is_some()
            || self.reveal_mark.get()
            || view.width <= px(0.)
            || view.height <= px(0.)
        {
            return false;
        }
        let Some(current) = self.get(t) else {
            return false;
        };
        let mut page = t.page;
        let mut extent = self.extent(current, view);
        let old = self.scroll.offset();
        let mut top = -old.y - delta.y;
        let gap = px(GAP);
        // Consume a large trackpad delta across as many already rendered
        // sheets as possible. Never mix rasters from distinct revisions.
        while top < px(0.) && page > 1 {
            let Some(prev) = self.neighbor(t, page - 1) else {
                // No prior dimensions yet. Land on the previous sheet once
                // measured, without inventing a height from the current sheet.
                if page == t.page {
                    let target = page - 1;
                    self.active.as_mut().unwrap().page = target;
                    self.reset_marks();
                    self.width_anchor.set(None);
                    self.arrival.set(Some((target, old.x, true)));
                    self.scroll.set_offset(Default::default());
                    if self.region.is_some() {
                        self.region = Some(Default::default());
                    }
                    return true;
                }
                break;
            };
            page -= 1;
            extent = self.extent(prev, view);
            top += extent.height + gap;
        }
        while top >= extent.height + gap && page < current.count {
            let Some(next) = self.neighbor(t, page + 1) else {
                // Activate the requested page so it receives rendering
                // priority even when a large wheel delta outran prefetch.
                page += 1;
                top = px(0.);
                break;
            };
            top -= extent.height + gap;
            page += 1;
            extent = self.extent(next, view);
        }
        let max_y = if page == current.count {
            (extent.height - view.height).max(px(0.))
        } else {
            extent.height + gap - px(0.01)
        };
        let x = (old.x + delta.x).clamp((view.width - extent.width).min(px(0.)), px(0.));
        let next = point(x, -top.clamp(px(0.), max_y));
        if page != t.page {
            self.active.as_mut().unwrap().page = page;
            self.width_anchor.set(None);
            self.reset_marks();
            if self.region.is_some() {
                self.region = Some(Default::default());
            }
            self.message.clear();
        } else if next == old {
            return false;
        }
        self.scroll.set_offset(next);
        true
    }

    pub(super) fn inactive_stack(
        &self,
        t: &PdfTarget,
        state: &vault::PdfState,
        page: &Page,
        content: Div,
    ) -> AnyElement {
        let fit_width = state.zoom == vault::PdfState::FIT_WIDTH;
        let sheet = |p: &Page| {
            let item = div().flex_none().relative();
            match state.zoom {
                0 => item.size_full(),
                vault::PdfState::FIT_HEIGHT => item
                    .h_full()
                    .aspect_ratio(p.width as f32 / p.height.max(1) as f32),
                vault::PdfState::FIT_WIDTH => item
                    .w_full()
                    .aspect_ratio(p.width as f32 / p.height.max(1) as f32),
                code => {
                    let scale = Self::zoom_scale(code);
                    item.w(px(p.width as f32 * scale))
                        .h(px(p.height as f32 * scale))
                }
            }
        };
        let [x, y] = state.scroll;
        let mut stack = div()
            .absolute()
            .size_full()
            .flex()
            .flex_col()
            .items_start()
            .left(-px(f32::from(x)))
            .top(-px(f32::from(y)))
            .child(sheet(page).child(content));
        for n in 1..PAGE_LIMIT as u32 {
            let Some(number) = t.page.checked_add(n).filter(|&next| next <= page.count) else {
                break;
            };
            let Some(next) = self.neighbor(t, number) else {
                break;
            };
            let mut target = PdfTarget::new(t.path.clone());
            target.page = number;
            stack = stack.child(sheet(next).mt(px(GAP)).child(self.content(&target, false)));
        }
        let area = div().size_full().relative().overflow_hidden();
        if fit_width && let Some(top) = state.width_top {
            let fraction = f32::from(top) / f32::from(u16::MAX);
            return area
                .child(sheet(page).child(stack.top(relative(-fraction))))
                .into_any_element();
        }
        area.child(stack).into_any_element()
    }

    pub(super) fn following_pages(&self, t: &PdfTarget, cx: &Context<Desk>) -> Vec<AnyElement> {
        let mut pages = Vec::new();
        if !self.continuous() {
            return pages;
        }
        let Some(count) = self.page_count(t) else {
            return pages;
        };
        for delta in 1..PAGE_LIMIT as u32 {
            let Some(page) = t.page.checked_add(delta).filter(|&n| n <= count) else {
                break;
            };
            let mut target = PdfTarget::new(t.path.clone());
            target.page = page;
            let mut paper = div().flex_none().relative().mt(px(GAP)).w_full().h_full();
            let ready = self.neighbor(t, page);
            if let Some(p) = ready {
                if self.zoom == vault::PdfState::FIT_HEIGHT {
                    paper = div()
                        .relative()
                        .flex_none()
                        .mt(px(GAP))
                        .h_full()
                        .self_start()
                        .aspect_ratio(p.width as f32 / p.height.max(1) as f32);
                } else if self.zoom == vault::PdfState::FIT_WIDTH {
                    paper = div()
                        .relative()
                        .flex_none()
                        .mt(px(GAP))
                        .w_full()
                        .self_start()
                        .aspect_ratio(p.width as f32 / p.height.max(1) as f32);
                } else if self.zoom > 0 {
                    let scale = Self::zoom_scale(self.zoom);
                    paper = paper
                        .w(px(p.width as f32 * scale))
                        .h(px(p.height as f32 * scale));
                }
                paper = paper.child(self.content(&target, true));
                if self.find.as_ref().is_none_or(|f| !f.searching())
                    && self.region.is_none()
                    && ((self.browse_annotations && !p.annotations.is_empty())
                        || p.annotations.iter().any(|m| m.target_page.is_some()))
                {
                    paper = paper.child(self.annotation_layer(
                        &target,
                        p.width as f32 / p.height.max(1) as f32,
                        cx,
                    ));
                }
            } else if self.get(&target).is_none() {
                // Reserve a viewport while the next raster loads. Never display
                // a cached page whose stamp differs from the active page.
                paper = paper.child(self.content(&target, true));
            }
            let anchor = t.clone();
            let epoch = self.annotation_epoch;
            let stamp = self.cache.get(&key(t)).and_then(|c| c.stamp);
            pages.push(
                paper
                    .id(("pdf-following", page as usize))
                    .cursor_pointer()
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.pdf.active.as_ref() == Some(&anchor)
                            && s.pdf.annotation_epoch == epoch
                            && stamp.is_some()
                            && s.pdf.cache.get(&key(&anchor)).and_then(|c| c.stamp) == stamp
                            && s.pdf.continuous()
                            && s.v.pdf_stamp(&anchor.path) == stamp
                        {
                            s.goto_pdf_page(page, w, cx);
                        }
                    }))
                    .into_any_element(),
            );
            if ready.is_none() {
                break;
            }
            if page == count {
                // A short final page must still be able to reach the top.
                pages.push(div().flex_none().h_full().w_full().into_any_element());
            }
        }
        pages
    }
}

pub(super) fn capture(owner: WeakEntity<Desk>) -> impl IntoElement {
    canvas(
        |b, w, _| w.insert_hitbox(b, HitboxBehavior::Normal),
        move |_, hit, w, _| {
            let hit = hit.id;
            w.on_mouse_event(move |e: &ScrollEvent, phase, w, cx| {
                if phase.bubble()
                    || e.modifiers != Modifiers::default()
                    || !hit.should_handle_scroll(w)
                {
                    return;
                }
                let delta = e.delta.pixel_delta(px(40.));
                if delta.y == px(0.) {
                    return;
                }
                let _ = owner.update(cx, |desk, cx| {
                    if !desk.pdf.continuous() {
                        return;
                    }
                    cx.stop_propagation();
                    if desk.pdf.scroll_pages(delta) {
                        cx.notify();
                    }
                });
            });
        },
    )
    .absolute()
    .inset_0()
}
