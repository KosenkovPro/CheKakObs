use super::*;

use vault::{DocumentFooter, FooterPosition};

impl Panel {
    pub(super) fn footer_position(&self) -> Option<FooterPosition> {
        if let Some(position) = &self.restore_footer {
            return Some((**position).clone());
        }
        let report = self.result.as_ref().and_then(|r| r.as_ref().ok());
        let scroll = (-f32::from(self.scroll.offset().y)).round() as u32;
        let mut position = FooterPosition {
            scroll: scroll.min(FooterPosition::MAX_SCROLL),
            ..Default::default()
        };
        for i in 0..2 {
            if let Some((index, page)) = &self.detail[i]
                && (self.page[i]..self.page[i] + PAGE).contains(index)
            {
                position.excerpts[i] = page.excerpt_position(&self.target_rev);
            }
            position.exceptions[i] = self.exceptions[i]
                .iter()
                .filter(|p| FooterPosition::valid_source(p))
                .take(FooterPosition::MAX_FOLDS)
                .cloned()
                .collect();
            if (self.page[i] != 0 || scroll != 0 || position.excerpts[i].is_some())
                && let Some(r) = report
            {
                let groups = if i == 0 { &r.linked } else { &r.plain };
                position.anchors[i] = groups
                    .get(self.page[i])
                    .filter(|g| FooterPosition::valid_source(&g.path))
                    .map(|g| g.path.clone());
            }
        }
        (position != FooterPosition::default()).then_some(position)
    }

    pub(super) fn apply_footer_position(&mut self, report: &Report) {
        let Some(mut saved) = self.restore_footer.take() else {
            return;
        };
        let mut same_top = true;
        for (i, groups) in [&report.linked, &report.plain].into_iter().enumerate() {
            if let Some(anchor) = &saved.anchors[i] {
                let index = groups.iter().position(|g| &g.path == anchor);
                self.page[i] = index.unwrap_or_default() / PAGE * PAGE;
                same_top &= index == Some(self.page[i]);
            } else if saved.scroll != 0 && !groups.is_empty() {
                same_top = false;
            }
            if saved.excerpts[i].is_some() {
                let restored = self.detail[i]
                    .as_ref()
                    .is_some_and(|(index, _)| (self.page[i]..self.page[i] + PAGE).contains(index));
                if !restored {
                    self.detail[i] = None;
                    same_top = false;
                }
            }
            if !saved.exceptions[i].is_empty() {
                for group in groups {
                    if saved.exceptions[i].remove(&group.path) {
                        self.exceptions[i].insert(group.path.clone());
                        if saved.exceptions[i].is_empty() {
                            break;
                        }
                    }
                }
            }
        }
        let y = if same_top { saved.scroll } else { 0 };
        self.scroll.set_offset(point(px(0.), px(-(y as f32))));
    }
}

pub(super) const DEFAULT: u16 = DocumentFooter::DEFAULT;
pub(super) const MIN: u16 = DocumentFooter::MIN;
pub(super) const MAX: u16 = DocumentFooter::MAX;

impl Tab {
    pub(crate) fn snapshot_footer(&self, cx: &App) -> DocumentFooter {
        if !self.show_footer {
            return DocumentFooter::new(false);
        }
        let Some(p) = &self.footer else {
            return self
                .saved_footer
                .clone()
                .unwrap_or_else(|| DocumentFooter::new(true));
        };
        let input = p.filter.read(cx);
        let filter = if input.is_composing() {
            p.query.clone()
        } else {
            input.value().to_string()
        };
        DocumentFooter {
            visible: true,
            height: p.footer_height,
            options: p.window_options(),
            show_filter: p.show_filter,
            position: if vault::WindowPanel::filter_valid(&filter)
                && (!p.show_filter || filter == p.query)
            {
                p.footer_position()
            } else {
                None
            },
            filter: if vault::WindowPanel::filter_valid(&filter) {
                filter
            } else {
                String::new()
            },
        }
    }

    pub(super) fn open_footer(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Desk>,
        lang: vault::UiLanguage,
    ) {
        if self.footer.is_some() {
            return;
        }
        let mut p = Panel::new(w, cx, lang);
        if let Some(saved) = self.saved_footer.take() {
            p.footer_height = saved.height.clamp(MIN, MAX);
            p.restore_options(saved.options);
            p.show_filter = saved.show_filter;
            p.restore_footer = saved.position.map(Box::new);
            if p.show_filter {
                p.query = saved.filter.clone();
            }
            if !saved.filter.is_empty() {
                p.filter
                    .update(cx, |q, cx| q.set_value(saved.filter, w, cx));
            }
        }
        self.footer = Some(p);
    }
}

#[derive(Clone, Copy)]
struct Grip {
    panel: EntityId,
    start: Pixels,
    height: u16,
}

impl Render for Grip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.)).cursor(CursorStyle::ResizeRow)
    }
}

fn dragged_height(height: u16, delta: f32) -> u16 {
    (f32::from(height) + delta)
        .round()
        .clamp(f32::from(MIN), f32::from(MAX)) as u16
}

impl Desk {
    pub(super) fn set_footer_height(
        &mut self,
        owner: EntityId,
        panel: EntityId,
        height: u16,
        cx: &mut Context<Self>,
    ) -> bool {
        if !(MIN..=MAX).contains(&height) || !self.workspace.backlinks {
            return false;
        }
        let Some(p) = self
            .tabs
            .iter_mut()
            .find(|t| t.e.entity_id() == owner && t.show_footer)
            .and_then(|t| t.footer.as_mut())
            .filter(|p| p.filter.entity_id() == panel)
        else {
            return false;
        };
        if p.footer_height != height {
            p.footer_height = height;
            cx.notify();
        }
        true
    }

    pub(super) fn footer_handle(
        &self,
        owner: EntityId,
        p: &Panel,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let panel = p.filter.entity_id();
        let height = p.footer_height;
        let accent = self.accent();
        let lang = self.appearance.language;
        div()
            .id("footer-height")
            .w_full()
            .h(px(6.))
            .flex_none()
            .cursor(CursorStyle::ResizeRow)
            .bg(self.chrome_line())
            .hover(move |d| d.bg(accent))
            .tooltip(move |w, cx| {
                gpui_component::tooltip::Tooltip::new(format!(
                    "{} · {height} px · {}",
                    lang.text("Высота блока", "Panel height"),
                    lang.text("Двойной щелчок для сброса", "Double-click to reset")
                ))
                .build(w, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        s.set_footer_height(owner, panel, DEFAULT, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .on_drag(
                Grip {
                    panel,
                    start: px(0.),
                    height,
                },
                |g, _, w, cx| {
                    let grip = Grip {
                        start: w.mouse_position().y,
                        ..*g
                    };
                    cx.new(|_| grip)
                },
            )
            .on_drag_move::<Grip>(cx.listener(move |s, e: &DragMoveEvent<Grip>, _, cx| {
                let grip = e.drag(cx);
                if grip.panel == panel {
                    let delta = f32::from(e.event.position.y - grip.start);
                    s.set_footer_height(owner, panel, dragged_height(grip.height, delta), cx);
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_is_relative_to_initial_height_and_clamps_at_both_ends() {
        assert_eq!(dragged_height(DEFAULT, -1000.), MIN);
        assert_eq!(dragged_height(DEFAULT, 1000.), MAX);
        assert_eq!(dragged_height(DEFAULT, 10.6), 287);
        assert_eq!(dragged_height(DEFAULT, 0.), DEFAULT);
    }
}
