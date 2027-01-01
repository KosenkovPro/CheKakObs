use super::*;
use serde_json::{Value, json};

pub(crate) struct Entry<'a> {
    pub label: &'a str,
    pub extension: Option<String>,
    pub depth: usize,
    folder: bool,
}
impl<'a> Entry<'a> {
    pub fn new(path: &'a str, note: bool) -> Self {
        let folder = path.ends_with('/');
        let base = path.trim_end_matches('/');
        let name = base.rsplit('/').next().unwrap_or(base);
        let (label, extension) = match name.rsplit_once('.') {
            Some((stem, ext)) if !folder && !stem.is_empty() && !ext.is_empty() => {
                (stem, (!note).then(|| ext.to_ascii_uppercase()))
            }
            _ => (name, None),
        };
        Self {
            label,
            extension,
            depth: base.matches('/').count(),
            folder,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Style {
    text: Rgba,
    hover: Rgba,
    active: Rgba,
    selected: Rgba,
    highlight: Rgba,
    hover_bg: Rgba,
    active_bg: Rgba,
    selected_bg: Rgba,
    guide: Rgba,
    icon: Rgba,
    folded: Rgba,
    accent: Rgba,
    badge: Rgba,
    size: f32,
    line_height: f32,
    pub row_height: f32,
    insets: [[f32; 4]; 2],
    weights: [f32; 3],
    heading_colors: [Rgba; 4],
    heading_weights: [f32; 2],
    width: f32,
    margin: f32,
    padding: f32,
}

pub(crate) fn hex(c: Rgba) -> String {
    let b = |v: f32| (v * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b), b(c.a))
}
impl Style {
    pub fn new(d: &Desk) -> Self {
        Self::from_appearance(&d.appearance)
    }

    pub fn from_appearance(a: &vault::Appearance) -> Self {
        let theme = &a.theme_colors;
        let light = a.light;
        let get = |key, fallback| theme.get(light, key).map(rgba).unwrap_or(fallback);
        let palette = accent::themed(a);
        let mode = |day, night| rgb(if light { day } else { night });
        let muted = get("--text-muted", mode(0x606060, 0xb3b3b3));
        let accent = get("--text-accent", rgb(palette.text[usize::from(!light)]));
        let text = get(
            "--nav-item-color",
            get("--text-normal", mode(0x272433, 0xeeeaf9)),
        );
        let icon = get("--nav-collapse-icon-color", muted);
        let lengths = theme.tasks(light);
        let heading = get("--nav-heading-color", text);
        let heading_hover = get("--nav-heading-color-hover", heading);
        let heading_colors = [
            heading,
            heading_hover,
            get("--nav-heading-color-collapsed", muted),
            get(
                "--nav-heading-color-collapsed-hover",
                get("--nav-heading-color-colapsed-hover", heading_hover),
            ),
        ];
        let size = lengths
            .nav_size
            .map_or(14., |v| v.pixels(14., 16., 0.).clamp(8., 22.));
        let line_height = (size * 1.4).ceil().max(16.);
        let insets = [false, true].map(|folder| {
            lengths
                .navigation_padding(folder, size)
                .unwrap_or([5., 8., 5., 8.])
        });
        // Both editors virtualize a uniform list. Reserve enough space for the
        // taller of the folder and file styles and center the shorter contents.
        let row_height = line_height + insets.iter().map(|p| p[0] + p[2]).fold(0., f32::max);
        Self {
            text,
            icon,
            line_height,
            row_height,
            insets,
            weights: lengths.navigation_weights(),
            heading_colors,
            heading_weights: lengths.heading_weights(),
            hover: get("--nav-item-color-hover", text),
            active: get("--nav-item-color-active", text),
            selected: get("--nav-item-color-selected", accent),
            highlight: get("--nav-item-color-highlighted", text),
            hover_bg: get(
                "--nav-item-background-hover",
                get("--background-modifier-hover", mode(0xeaeaea, 0x303030)),
            ),
            active_bg: get(
                "--nav-item-background-active",
                get(
                    "--background-modifier-active-hover",
                    mode(0xe0e0e0, 0x393939),
                ),
            ),
            selected_bg: get(
                "--nav-item-background-selected",
                get(
                    "--text-selection",
                    rgb(palette.selected[usize::from(!light)]),
                ),
            ),
            guide: get(
                "--nav-indentation-guide-color",
                get("--background-modifier-border", mode(0xdcdcdc, 0x383838)),
            ),
            folded: get("--nav-collapse-icon-color-collapsed", icon),
            accent,
            badge: muted,
            size,
            width: lengths
                .nav_guide
                .map_or(1., |v| v.pixels(size, 16., 0.).clamp(0., 8.)),
            margin: lengths
                .nav_margin
                .map_or(7., |v| v.pixels(size, 16., 0.).clamp(0., 64.)),
            padding: lengths
                .nav_padding
                .map_or(7., |v| v.pixels(size, 16., 0.).clamp(0., 64.)),
        }
    }

    pub fn describe(self) -> Value {
        json!({"heading":self.describe_heading(),"rowHeightPx":self.row_height,"fontSizePx":self.size,"lineHeightPx":self.line_height,
            "itemPaddingPx":self.insets[0],"parentPaddingPx":self.insets[1],
            "fontWeight":self.weights[0],"fontWeightActive":self.weights[1],"fontWeightHover":self.weights[2],
            "guideWidthPx":self.width,"childMarginPx":self.margin,"childPaddingPx":self.padding,
            "text":hex(self.text),"hover":hex(self.hover),"active":hex(self.active),
            "selected":hex(self.selected),"highlighted":hex(self.highlight),
            "backgroundHover":hex(self.hover_bg),"backgroundActive":hex(self.active_bg),
            "backgroundSelected":hex(self.selected_bg),"guide":hex(self.guide),
            "chevron":hex(self.icon),"chevronCollapsed":hex(self.folded),"cursor":hex(self.accent)})
    }

    pub fn describe_heading(self) -> Value {
        let [normal, hover, collapsed, collapsed_hover] = self.heading_colors.map(hex);
        json!({"text":normal,"hover":hover,"collapsed":collapsed,"collapsedHover":collapsed_hover,
            "fontWeight":self.heading_weights[0],"fontWeightHover":self.heading_weights[1],
            "chevron":hex(self.icon),"chevronCollapsed":hex(self.folded),"backgroundHover":hex(self.hover_bg)})
    }

    pub fn heading(self, button: Stateful<Div>, label: String, folded: bool) -> Stateful<Div> {
        let tooltip = label.clone();
        self.heading_sample(
            button
                .role(Role::Button)
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(w, cx)
                })
                .aria_label(label.clone())
                .cursor_pointer(),
            label,
            folded,
        )
    }

    fn heading_sample(self, button: Stateful<Div>, label: String, folded: bool) -> Stateful<Div> {
        let i = usize::from(folded) * 2;
        let (title, count) = label
            .split_once(" · ")
            .map_or((label.as_str(), None), |(name, stats)| {
                (name, Some(stats.to_owned()))
            });
        let (glyph, color) = if folded {
            (Icon::ChevronRight, self.folded)
        } else {
            (Icon::ChevronDown, self.icon)
        };
        button
            .w_full()
            .min_w_0()
            .flex_none()
            .flex()
            .items_center()
            .gap_1()
            .rounded_sm()
            .px_2()
            .py_1()
            .text_xs()
            .text_color(self.heading_colors[i])
            .font_weight(FontWeight(self.heading_weights[0]))
            .hover(move |d| {
                d.bg(self.hover_bg)
                    .text_color(self.heading_colors[i + 1])
                    .font_weight(FontWeight(self.heading_weights[1]))
            })
            .child(
                div()
                    .flex_none()
                    .child(Desk::colored_glyph(glyph, 13., color)),
            )
            .child(div().min_w_0().flex_1().truncate().child(title.to_owned()))
            .when_some(count, |d, stats| {
                d.child(div().flex_none().max_w(px(112.)).truncate().child(stats))
            })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep layout inputs separate from the state of the rendered view"
    )]
    pub fn row(
        self,
        button: Stateful<Div>,
        path: &str,
        note: bool,
        collapsed: bool,
        active: bool,
        selected: bool,
        cursor: bool,
    ) -> Stateful<Div> {
        self.paint(
            button.role(Role::Button).aria_label(path.to_owned()),
            path,
            note,
            collapsed,
            active,
            selected,
            cursor,
        )
    }

    pub fn sample(self, light: bool, l: vault::UiLanguage) -> Div {
        let paths = [
            l.text("Путешествие/", "Trip/"),
            l.text("Путешествие/Маршрут.md", "Trip/Itinerary.md"),
            l.text("Путешествие/Карта.pdf", "Trip/Map.pdf"),
            l.text("Путешествие/Билеты/", "Trip/Tickets/"),
        ];
        div()
            .flex()
            .flex_col()
            .child(self.heading_sample(
                div().id(("nav-heading-preview", usize::from(light) * 2)),
                l.text("Ссылки", "Linked mentions").into(),
                false,
            ))
            .child(self.heading_sample(
                div().id(("nav-heading-preview", usize::from(light) * 2 + 1)),
                l.text("Без ссылки", "Unlinked mentions").into(),
                true,
            ))
            .children(paths.into_iter().enumerate().map(|(i, path)| {
                self.paint(
                    div().id(("nav-style-preview", usize::from(light) * 4 + i)),
                    path,
                    i == 1,
                    i == 3,
                    i == 1,
                    i == 2,
                    i == 3,
                )
            }))
    }

    pub(crate) fn bookmark_icon(self, item: &vault::MarkItem, folded: bool) -> Div {
        let mut slot = div().flex_none().flex().items_center().w(px(20.));
        if item.group() {
            slot = slot.child(self.tag_icon(folded));
        } else {
            slot = slot.child(Desk::colored_glyph(
                crate::bookmarks::reveal::icon(item),
                15.,
                self.icon,
            ));
        }
        slot
    }

    pub(crate) fn tag_icon(self, collapsed: bool) -> impl IntoElement {
        let (glyph, color) = if collapsed {
            (Icon::ChevronRight, self.folded)
        } else {
            (Icon::ChevronDown, self.icon)
        };
        Desk::colored_glyph(glyph, 13., color)
    }

    pub(crate) fn row_frame(
        self,
        button: Stateful<Div>,
        level_count: usize,
        parent: bool,
        active: bool,
        selected: bool,
        cursor: bool,
    ) -> Stateful<Div> {
        let [top, right, bottom, left] = self.insets[usize::from(parent)];
        let step = (self.padding + self.margin).min(96.);
        // Bound the visual indentation, keeping deep names readable in narrow panes.
        let depth = if step > 0. {
            level_count.min(32).min((96. / step).floor() as usize)
        } else {
            0
        };
        let text = if selected {
            self.selected
        } else if active {
            self.active
        } else if cursor {
            self.highlight
        } else {
            self.text
        };
        button
            .relative()
            .w_full()
            .h(px(self.row_height))
            .flex_none()
            .flex()
            .items_center()
            .rounded_md()
            .pt(px(top))
            .pb(px(bottom))
            .pr(px(right))
            .pl(px(left + step * depth as f32))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(self.size))
            .line_height(px(self.line_height))
            .font_weight(FontWeight(self.weights[usize::from(active)]))
            .text_color(text)
            .when(active && !selected, |d| d.bg(self.active_bg))
            .when(selected, |d| d.bg(self.selected_bg))
            .when(!selected, |d| {
                d.hover(move |s| {
                    s.bg(self.hover_bg)
                        .text_color(self.hover)
                        .font_weight(FontWeight(self.weights[2]))
                })
            })
            .when(cursor, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(self.accent),
                )
            })
            .when(self.width > 0., |d| {
                d.children((0..depth).map(|level| {
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(self.insets[1][3] + self.margin + step * level as f32))
                        .w(px(self.width))
                        .bg(self.guide)
                }))
            })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "Keep layout inputs separate from the state of the rendered view"
    )]
    fn paint(
        self,
        button: Stateful<Div>,
        path: &str,
        note: bool,
        collapsed: bool,
        active: bool,
        selected: bool,
        cursor: bool,
    ) -> Stateful<Div> {
        let entry = Entry::new(path, note);
        self.row_frame(button, entry.depth, entry.folder, active, selected, cursor)
            .when(entry.folder, |d| {
                let (glyph, color) = if collapsed {
                    (Icon::ChevronRight, self.folded)
                } else {
                    (Icon::ChevronDown, self.icon)
                };
                d.child(
                    div()
                        .flex_none()
                        .w(px(16.))
                        .child(Desk::colored_glyph(glyph, 13., color)),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .child(entry.label.to_owned()),
            )
            .when_some(entry.extension, |d, ext| {
                d.child(
                    div()
                        .flex_none()
                        .ml_1()
                        .max_w(px(60.))
                        .truncate()
                        .text_size(px(10.))
                        .text_color(self.badge)
                        .child(ext),
                )
            })
    }
}

struct EntryTip {
    path: String,
    lines: Vec<String>,
}

impl Render for EntryTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .max_w(px(460.))
            .whitespace_normal()
            .child(self.path.clone())
            .children(
                self.lines
                    .iter()
                    .cloned()
                    .map(|line| div().text_xs().child(line)),
            )
    }
}

// Build the job only after the hover delay, never while laying out the list.
pub(crate) fn entry_tip(
    vault: &std::sync::Weak<Vault>,
    path: &str,
    lang: vault::UiLanguage,
    w: &mut Window,
    cx: &mut App,
) -> AnyView {
    let Some(vault) = vault.upgrade() else {
        return cx.new(|_| EmptyTip).into();
    };
    let path = path.to_owned();
    let content = cx.new(|cx: &mut Context<EntryTip>| {
        let name = path.clone();
        let job = cx.background_executor().spawn(async move {
            vault
                .explorer_metadata(&name)
                .ok()
                .map(|meta| meta.lines(lang))
        });
        cx.spawn(async move |this, cx| {
            if let Some(lines) = job.await {
                let _ = this.update(cx, |tip, cx| {
                    tip.lines = lines;
                    cx.notify();
                });
            }
        })
        .detach();
        EntryTip {
            path,
            lines: Vec::new(),
        }
    });
    gpui_component::tooltip::Tooltip::element(move |_, _| content.clone()).build(w, cx)
}

pub(crate) struct EmptyTip;
impl Render for EmptyTip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
