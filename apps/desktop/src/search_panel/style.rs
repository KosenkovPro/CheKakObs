use super::*;

#[derive(Clone, Copy)]
pub(crate) struct Style {
    icon: Rgba,
    clear: Rgba,
    sizes: [f32; 2],
    pub background: Rgba,
    pub marker: Rgba,
}

impl Style {
    pub fn resolve(a: &vault::Appearance) -> Self {
        let theme = &a.theme_colors;
        let get = |key| theme.get(a.light, key).map(rgba);
        let muted =
            get("--text-muted").unwrap_or_else(|| rgb(if a.light { 0x606060 } else { 0xb3b3b3 }));
        Self {
            icon: get("--search-icon-color").unwrap_or(muted),
            clear: get("--search-clear-button-color").unwrap_or(muted),
            sizes: theme.tasks(a.light).search_sizes(),
            background: get("--search-result-background").unwrap_or_else(|| rgba(0)),
            marker: get("--text-highlight-bg")
                .unwrap_or_else(|| rgb(if a.light { 0xe4c6ff } else { 0x684980 })),
        }
    }

    pub fn describe(self) -> serde_json::Value {
        use crate::tree_style::hex;
        serde_json::json!({
            "iconColor":hex(self.icon), "iconSizePx":self.sizes[0],
            "clearColor":hex(self.clear), "clearSizePx":self.sizes[1],
            "resultBackground":hex(self.background), "highlight":hex(self.marker)
        })
    }

    fn glyph(self, clear: bool) -> impl IntoElement {
        let (icon, color) = if clear {
            (Icon::ClearQuery, self.clear)
        } else {
            (Icon::Search, self.icon)
        };
        Desk::colored_glyph(icon, self.sizes[usize::from(clear)], color)
    }

    fn highlight(self, before: &str, matched: &str, after: &str) -> StyledText {
        let range = before.len()..before.len() + matched.len();
        StyledText::new(format!("{before}{matched}{after}")).with_highlights([(
            range,
            HighlightStyle {
                background_color: Some(self.marker.into()),
                ..Default::default()
            },
        )])
    }

    pub fn excerpt(self, hit: &vault::SearchHit) -> StyledText {
        if hit.match_bytes() > hit.matched.len() {
            self.highlight(&hit.before, &hit.matched, &format!("…{}", hit.after))
        } else {
            self.highlight(&hit.before, &hit.matched, &hit.after)
        }
    }

    pub fn sample(self, lang: vault::UiLanguage, ink: Rgba, panel: Rgba) -> Div {
        let term = lang.text("маяк", "lighthouse");
        div()
            .flex()
            .flex_col()
            .gap_1()
            .rounded_md()
            .p_2()
            .bg(panel)
            .text_color(ink)
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(self.glyph(false))
                    .child(div().min_w_0().flex_1().truncate().child(term))
                    .child(self.glyph(true)),
            )
            .child(
                div()
                    .rounded_sm()
                    .p_1()
                    .bg(self.background)
                    .child(self.highlight(
                        lang.text("Старый ", "The old "),
                        term,
                        lang.text(" у моря", " by the sea"),
                    )),
            )
    }
}

impl Desk {
    pub(crate) fn vault_search_input(
        &self,
        input: &Entity<InputState>,
        cx: &App,
        bind: impl FnOnce(Stateful<Div>) -> Stateful<Div>,
    ) -> Input {
        let style = Style::resolve(&self.appearance);
        let lang = self.appearance.language;
        let label = lang.text("Очистить запрос", "Clear query");
        let hover = self.chrome_hover();
        let field = Input::new(input).prefix(style.glyph(false));
        if input.read(cx).value().is_empty() {
            return field;
        }
        let clear = div()
            .id("search-clear")
            .role(Role::Button)
            .aria_label(label)
            .size(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .rounded_md()
            .hover(move |d| d.bg(hover))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                w.prevent_default();
                cx.stop_propagation();
            })
            .child(style.glyph(true));
        field.suffix(bind(clear))
    }
}
