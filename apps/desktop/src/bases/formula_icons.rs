use super::*;
use vault::bases::{CellIcon, HtmlRun};
use vault::theme_colors::{CalloutIcon, LucideIcon};

fn styled(value: &str, start: usize, end: usize, runs: &[HtmlRun], light: bool) -> Div {
    let highlights = runs.iter().filter_map(|run| {
        if run.start < start || run.end > end || run.start >= run.end || run.progress.is_some() {
            return None;
        }
        let s = run.style;
        let mut style = HighlightStyle::default();
        if s.bold {
            style.font_weight = Some(FontWeight::BOLD);
        }
        if s.italic {
            style.font_style = Some(FontStyle::Italic);
        }
        if s.strike {
            style.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            });
        }
        if s.underline {
            style.underline = Some(UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: false,
            });
        }
        if s.code {
            style.background_color =
                crate::reading::format_style(vault::Format::Code, light).background_color;
        }
        if s.highlight {
            style.background_color =
                crate::reading::format_style(vault::Format::Highlight, light).background_color;
        }
        if let Some(color) = s.color {
            style.color = Some(rgb(color).into());
        }
        if let Some(color) = s.background {
            style.background_color = Some(rgb(color).into());
        }
        Some((run.start - start..run.end - start, style))
    });
    let text = &value[start..end];
    div()
        .min_w_0()
        .when(!text.contains('\n'), |d| d.truncate())
        .child(StyledText::new(text.to_owned()).with_highlights(highlights))
}

impl Desk {
    pub(crate) fn formula_strip(
        &self,
        value: &str,
        icons: &[CellIcon],
        runs: &[HtmlRun],
        color: Rgba,
        size: f32,
    ) -> Div {
        self.formula_strip_scaled(value, icons, runs, color, size, 1.)
    }

    pub(crate) fn formula_strip_scaled(
        &self,
        value: &str,
        icons: &[CellIcon],
        runs: &[HtmlRun],
        color: Rgba,
        size: f32,
        scale: f32,
    ) -> Div {
        let mut strip = div()
            .flex()
            .items_center()
            .min_w_0()
            .max_w_full()
            .overflow_hidden();
        let mut cursor = 0;
        let mut icons = icons.iter().take(32).peekable();
        let mut gauges = runs
            .iter()
            .filter(|r| r.progress.is_some())
            .take(32)
            .peekable();
        for n in 0..64usize {
            let icon_start = icons.peek().map_or(usize::MAX, |r| r.start);
            let gauge_start = gauges.peek().map_or(usize::MAX, |r| r.start);
            let start = icon_start.min(gauge_start);
            if start == usize::MAX {
                break;
            }
            if cursor < start {
                strip = strip.child(styled(value, cursor, start, runs, self.appearance.light));
            }
            if icon_start < gauge_start {
                let Some(span) = icons.next() else { break };
                let Some(icon) = LucideIcon::from_name(span.name) else {
                    break;
                };
                let name = span.name;
                strip = strip.child(
                    crate::reading::callout_icons::sample(CalloutIcon::Lucide(icon), color, size)
                        .id(("base-lucide", n))
                        .role(Role::Image)
                        .aria_label(name)
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(name).build(w, cx)
                        }),
                );
                cursor = span.end;
            } else {
                let Some(run) = gauges.next() else { break };
                let ratio = run.progress.unwrap_or_default().clamp(0., 1.);
                let label = value[run.start..run.end].trim().to_owned();
                strip = strip.child(
                    div()
                        .id(("base-progress", n))
                        .role(Role::ProgressIndicator)
                        .aria_label(label.clone())
                        .flex()
                        .items_center()
                        .gap_1()
                        .min_w_0()
                        .max_w_full()
                        .child(
                            div()
                                .w(px(80. * scale))
                                .min_w(px(20. * scale))
                                .h(px(8. * scale))
                                .rounded_full()
                                .overflow_hidden()
                                .bg(self.selected())
                                .child(div().h_full().w(relative(ratio)).bg(self.accent())),
                        )
                        .child(
                            div()
                                .when(scale == 1., |d| d.text_xs())
                                .when(scale != 1., |d| d.text_size(px(12. * scale)))
                                .flex_none()
                                .child(label),
                        ),
                );
                cursor = run.end;
            }
        }
        if cursor < value.len() {
            strip = strip.child(styled(
                value,
                cursor,
                value.len(),
                runs,
                self.appearance.light,
            ));
        }
        strip
    }
}
