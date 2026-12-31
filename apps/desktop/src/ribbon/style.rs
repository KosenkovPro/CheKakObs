use super::*;

#[derive(Clone, Copy)]
pub(crate) struct Style {
    width: f32,
    padding: [f32; 4],
    background: Rgba,
    collapsed: Rgba,
    divider: Rgba,
}

impl Style {
    pub(crate) fn resolve(a: &vault::Appearance) -> Self {
        let theme = &a.theme_colors;
        let (width, padding) = theme.tasks(a.light).ribbon_dimensions();
        let color = |key| theme.get(a.light, key).map(rgba);
        let background = color("--ribbon-background")
            .or_else(|| color("--background-secondary"))
            .unwrap_or_else(|| rgb(if a.light { 0xf6f6f6 } else { 0x262626 }));
        let collapsed = color("--ribbon-background-collapsed").unwrap_or(background);
        let divider = color("--background-modifier-border")
            .unwrap_or_else(|| rgb(if a.light { 0xdcdcdc } else { 0x383838 }));
        Self {
            width,
            padding,
            background,
            collapsed,
            divider,
        }
    }

    fn background(self, collapsed: bool) -> Rgba {
        if collapsed {
            self.collapsed
        } else {
            self.background
        }
    }

    pub(super) fn bar(self, collapsed: bool) -> Div {
        let [top, right, bottom, left] = self.padding;
        div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .w(px(self.width))
            .pt(px(top))
            .pr(px(right))
            .pb(px(bottom))
            .pl(px(left))
            .bg(self.background(collapsed))
            .border_r_1()
            .border_color(self.divider)
            .text_lg()
    }

    pub(crate) fn describe(self) -> serde_json::Value {
        serde_json::json!({
            "widthPx":self.width, "paddingPx":self.padding,
            "background":tree_style::hex(self.background),
            "backgroundCollapsed":tree_style::hex(self.collapsed),
            "divider":tree_style::hex(self.divider)
        })
    }

    pub(crate) fn sample(self, l: vault::UiLanguage, ink: Rgba) -> Div {
        let mut row = div().flex().flex_wrap().gap_3();
        for (collapsed, label) in [
            (false, l.text("Панель открыта", "Sidebar open")),
            (true, l.text("Панель свёрнута", "Sidebar collapsed")),
        ] {
            let bar = self
                .bar(collapsed)
                .children([Icon::Search, Icon::Graph].map(|icon| {
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(32.))
                        .h(px(SLOT_HEIGHT))
                        .child(Desk::colored_glyph(icon, 18., ink))
                }));
            row = row.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_xs()
                    .child(label)
                    .child(bar),
            );
        }
        row
    }
}

impl Desk {
    pub(crate) fn ribbon_width(&self) -> f32 {
        if self.ribbon_shown() {
            self.appearance
                .theme_colors
                .tasks(self.appearance.light)
                .ribbon_dimensions()
                .0
        } else {
            0.
        }
    }

    pub(super) fn ribbon_collapsed(&self) -> bool {
        if self.sidebars_swapped() {
            !self.inspector_strip() && (!self.sidebar_visible() || self.inspector_docked())
        } else {
            !self.left
        }
    }

    pub(super) fn ribbon_style(&self) -> serde_json::Value {
        let style = Style::resolve(&self.appearance);
        let collapsed = self.ribbon_collapsed();
        let mut data = style.describe();
        data["sidebarCollapsed"] = collapsed.into();
        data["currentBackground"] = tree_style::hex(style.background(collapsed)).into();
        data
    }
}
