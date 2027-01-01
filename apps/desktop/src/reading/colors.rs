//! Markdown decoration callbacks only receive a window. Keep the two
//! application palettes on the GPUI thread, just like installed font choices.
use super::*;
use std::cell::{Cell, RefCell};
use vault::theme_colors::Colors;
thread_local! {
    static COLORS:RefCell<Colors>=RefCell::new(Colors::default());
    static LIGHT: Cell<bool> = const { Cell::new(false) };
    static VERSION:Cell<u64>=const{Cell::new(0)};
}

pub(crate) fn configure(colors: &Colors, light: bool) {
    LIGHT.set(light);
    COLORS.with_borrow_mut(|current| {
        if current != colors {
            current.clone_from(colors);
            VERSION.set(VERSION.get().wrapping_add(1));
        }
    })
}
pub(crate) fn version() -> u64 {
    VERSION.get()
}
pub(crate) fn get(light: bool, key: &str) -> Option<Rgba> {
    COLORS.with_borrow(|c| c.get(light, key).map(rgba))
}
pub(crate) fn color(light: bool, key: &str, fallback: Rgba) -> Rgba {
    get(light, key).unwrap_or(fallback)
}
#[derive(Clone, Copy)]
pub(crate) struct QuoteStyle {
    pub width: f32,
    pub border: Rgba,
    pub background: Rgba,
    pub text: Option<Rgba>,
    pub italic: bool,
}

impl QuoteStyle {
    pub fn from_theme(theme: &Colors, light: bool, em: f32, accent: Rgba) -> Self {
        let (width, italic) = theme.tasks(light).blockquote(em);
        let value = |key| theme.get(light, key).map(rgba);
        Self {
            width,
            italic,
            border: value("--blockquote-border-color").unwrap_or(accent),
            background: value("--blockquote-background-color").unwrap_or(rgba(0x8888880a)),
            text: value("--blockquote-color"),
        }
    }

    // Match Live Preview's eight visible levels. The outer stripes are
    // decoration only, so folding, hit testing and source offsets stay intact.
    pub fn extra(self, depth: usize, scale: f32) -> f32 {
        depth.min(8).saturating_sub(1) as f32 * (self.width + 8. * scale)
    }

    pub fn nested<T: Styled + ParentElement>(self, row: T, depth: usize, scale: f32) -> T {
        let row = self.apply(row);
        let extra = self.extra(depth, scale);
        if extra <= 0. {
            return row;
        }
        let step = px(self.width + 8. * scale);
        row.relative().child(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, _| {
                    w.paint_quad(fill(bounds, self.background));
                    if self.width > 0. {
                        for i in 0..depth.min(8).saturating_sub(1) {
                            let x = bounds.left() + step * i as f32;
                            w.paint_quad(fill(
                                Bounds::new(
                                    point(x, bounds.top()),
                                    size(px(self.width), bounds.size.height),
                                ),
                                self.border,
                            ));
                        }
                    }
                },
            )
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-extra - self.width))
            .w(px(extra)),
        )
    }

    pub fn wrap(self, row: Div, depth: usize, scale: f32) -> Div {
        let inner = self
            .nested(div().min_w_0().child(row), depth, scale)
            .pl(px(8. * scale));
        div()
            .min_w_0()
            .w_full()
            .flex_none()
            .pl(px(self.extra(depth, scale)))
            .child(inner)
    }

    pub fn apply<T: Styled>(self, mut row: T) -> T {
        row.style().border_widths.left = Some(px(self.width).into());
        let mut row = row.border_color(self.border).bg(self.background).pl_2();
        if let Some(text) = self.text {
            row = row.text_color(text);
        }
        if self.italic { row.italic() } else { row }
    }
}

pub(crate) fn quote(light: bool, em: f32, accent: Rgba) -> QuoteStyle {
    COLORS.with_borrow(|theme| QuoteStyle::from_theme(theme, light, em, accent))
}

pub(crate) fn callout_icon(light: bool, id: &str, kind: &str) -> vault::theme_colors::CalloutIcon {
    COLORS.with_borrow(|theme| theme.callout_styles(light).icon(id, kind))
}
pub(crate) fn callout(light: bool, id: &str) -> Option<Rgba> {
    COLORS.with_borrow(|c| c.callout(light, id).map(rgba))
}
#[derive(Clone, Copy)]
pub(crate) struct CalloutBorder {
    pub widths: [f32; 4],
    pub color: Rgba,
}

impl CalloutBorder {
    pub fn from_theme(theme: &Colors, light: bool, id: &str, color: Rgba, em: f32) -> Self {
        let (widths, opacity) = theme.callout_styles(light).resolve(id, em);
        Self {
            widths,
            color: Rgba {
                a: color.a * opacity,
                ..color
            },
        }
    }

    pub fn row(mut self, first: bool, last: bool) -> Self {
        if !first {
            self.widths[0] = 0.;
        }
        if !last {
            self.widths[2] = 0.;
        }
        self
    }

    pub fn paint(self, area: Bounds<Pixels>, w: &mut Window) {
        let origin = area.origin;
        let [top, right, bottom, left] = self.widths.map(px);
        let width = area.size.width;
        let height = area.size.height;
        let top = top.min(height);
        let bottom = bottom.min(height - top);
        let left = left.min(width);
        let right = right.min(width - left);
        for (dx, dy, sx, sy) in [
            (px(0.), px(0.), width, top),
            (px(0.), height - bottom, width, bottom),
            (px(0.), top, left, height - top - bottom),
            (width - right, top, right, height - top - bottom),
        ] {
            if sx > px(0.) && sy > px(0.) {
                w.paint_quad(fill(
                    Bounds::new(origin + point(dx, dy), size(sx, sy)),
                    self.color,
                ));
            }
        }
    }

    pub fn apply<T: Styled>(self, mut el: T) -> T {
        let [top, right, bottom, left] = self.widths.map(|v| Some(px(v).into()));
        let edges = &mut el.style().border_widths;
        edges.top = top;
        edges.right = right;
        edges.bottom = bottom;
        edges.left = left;
        el.border_color(self.color)
    }
}

pub(crate) fn callout_border(light: bool, id: &str, color: Rgba, em: f32) -> CalloutBorder {
    COLORS.with_borrow(|theme| CalloutBorder::from_theme(theme, light, id, color, em))
}

pub(crate) fn frame<T: Styled>(
    el: T,
    rows: &[vault::ReadingLine],
    i: usize,
    color: Rgba,
    light: bool,
    em: f32,
) -> T {
    let owner = |n: usize| {
        let line = rows.get(n)?;
        if line.callout.is_some() {
            Some(n)
        } else {
            line.parent_callout
        }
    };
    let Some(header) = owner(i) else { return el };
    let Some(c) = rows.get(header).and_then(|line| line.callout.as_ref()) else {
        return el;
    };
    let first = i == header || owner(i.saturating_sub(1)) != Some(header);
    let next = if rows[i].layout.folded {
        rows[i].layout.fold_end.unwrap_or(i + 1)
    } else {
        i + 1
    };
    let last = c.fold == Some(true) || owner(next) != Some(header);
    callout_border(light, &c.identifier, color, em)
        .row(first, last)
        .apply(el)
}

pub(crate) fn note_weight() -> FontWeight {
    COLORS.with_borrow(|theme| {
        let style = if LIGHT.get() {
            &theme.light_tasks
        } else {
            &theme.dark_tasks
        };
        FontWeight(style.body_weight())
    })
}

pub(crate) fn strong_weight(light: bool, parent: FontWeight) -> FontWeight {
    COLORS.with_borrow(|theme| {
        let style = if light {
            &theme.light_tasks
        } else {
            &theme.dark_tasks
        };
        FontWeight(style.strong_weight(parent.0))
    })
}

pub(crate) fn tasks(light: bool) -> vault::theme_colors::TaskStyle {
    COLORS.with_borrow(|c| c.tasks(light))
}
pub(crate) fn task_strike(light: bool) -> Option<StrikethroughStyle> {
    (tasks(light).strike == Some(true)).then_some(StrikethroughStyle {
        thickness: px(1.),
        color: None,
    })
}
pub(crate) fn completed_task(light: bool) -> Rgba {
    color(
        light,
        "--checklist-done-color",
        rgb(if light { 0x6a6a73 } else { 0x9b9ba6 }),
    )
}

pub(crate) fn list_marker(light: bool, folded: bool) -> Rgba {
    let muted = color(
        light,
        "--text-muted",
        rgb(if light { 0x707078 } else { 0x9996a3 }),
    );
    let normal = color(light, "--list-marker-color", muted);
    if folded {
        color(light, "--list-marker-color-collapsed", normal)
    } else {
        normal
    }
}

pub(crate) fn editor_color(role: &str) -> Option<gpui::Hsla> {
    let light = LIGHT.get();
    use vault::theme_colors as css;
    let key = match role {
        "gutter" => css::GUTTER,
        "activeGutter" => css::ACTIVE_GUTTER,
        "activeLine" => css::ACTIVE_LINE,
        "activeNumber" => css::ACTIVE_NUMBER,
        "lineNumber" => css::NUMBER,
        "foreground" => "--text-normal",
        "background" => "--background-primary",
        "muted" => "--text-muted",
        "selection" => "--text-selection",
        "caret" => css::CURSOR,
        "error" => "--text-error",
        "invisible" => "--text-faint",
        _ => return None,
    };
    get(light, key)
        .or_else(|| match role {
            "caret" => get(light, "--caret-color").or_else(|| get(light, "--text-normal")),
            "activeNumber" => get(light, css::NUMBER),
            "lineNumber" => get(light, "--text-faint").or_else(|| get(light, "--text-muted")),
            "invisible" => get(light, "--text-muted"),
            _ => None,
        })
        .map(Into::into)
}

pub(crate) fn fold_column(em: f32) -> Option<f32> {
    tasks(LIGHT.get()).folding_offset(em)
}

pub(crate) fn guide_color(active: bool) -> Option<gpui::Hsla> {
    let name = if active {
        "--indentation-guide-color-active"
    } else {
        "--indentation-guide-color"
    };
    get(LIGHT.get(), name).map(Into::into)
}

pub(crate) fn heading(light: bool, level: usize, fallback: Rgba) -> Rgba {
    let key = match level {
        1 => "--h1-color",
        2 => "--h2-color",
        3 => "--h3-color",
        4 => "--h4-color",
        5 => "--h5-color",
        6 => "--h6-color",
        _ => return fallback,
    };
    color(light, key, fallback)
}
fn external_link(target: &str) -> bool {
    target.split_once(':').is_some_and(|(scheme, _)| {
        matches!(
            scheme.to_ascii_lowercase().as_str(),
            "http" | "https" | "mailto" | "ftp" | "tel"
        )
    })
}

pub(crate) fn styles_missing(light: bool) -> bool {
    COLORS.with_borrow(|theme| theme.styles_missing_links(light))
}

pub(crate) fn custom_missing_opacity(light: bool) -> bool {
    tasks(light).has_missing_opacity()
}

pub(crate) fn link(light: bool, target: &str, fallback: Rgba) -> Rgba {
    let base = color(light, "--link-color", fallback);
    if external_link(target) {
        color(light, "--link-external-color", base)
    } else {
        base
    }
}

#[derive(Clone, Copy)]
struct LinkPaint {
    em: f32,
    color: Rgba,
    weight: Option<FontWeight>,
    line: Option<UnderlineStyle>,
}

fn missing_color(style: &vault::theme_colors::TaskStyle, c: Rgba) -> Rgba {
    let [r, g, b, a] = style.missing_rgba([c.r, c.g, c.b, c.a]);
    Rgba { r, g, b, a }
}

impl LinkPaint {
    fn new(
        theme: &Colors,
        light: bool,
        external: bool,
        missing: bool,
        accent: Rgba,
        em: f32,
    ) -> Self {
        let style = theme.tasks(light);
        let get = |key| theme.get(light, key).map(rgba);
        let base = get("--link-color").unwrap_or(accent);
        let mut color = if external {
            get("--link-external-color").unwrap_or(base)
        } else if missing {
            get("--link-unresolved-color").unwrap_or(base)
        } else {
            base
        };
        if missing {
            color = missing_color(&style, color);
        }
        let width = style.link_width_for(external, false, em);
        let decoration = if missing {
            get("--link-unresolved-decoration-color").map(|c| missing_color(&style, c).into())
        } else {
            None
        };
        let line = Some(UnderlineStyle {
            thickness: px(width),
            color: decoration,
            wavy: missing && style.missing_wavy() == Some(true),
        });
        Self {
            em,
            color,
            weight: style.link_weight().map(FontWeight),
            line,
        }
    }

    fn state(
        mut self,
        theme: &Colors,
        light: bool,
        external: bool,
        missing: bool,
        hover: bool,
        underline: bool,
    ) -> Self {
        let style = theme.tasks(light);
        if hover
            && let Some(value) = theme.get(
                light,
                if external {
                    "--link-external-color-hover"
                } else {
                    "--link-color-hover"
                },
            )
        {
            self.color = rgba(value);
            if missing {
                self.color = missing_color(&style, self.color);
            }
        }
        let default = underline
            || (missing
                && (style.missing_wavy().is_some()
                    || theme
                        .get(light, "--link-unresolved-decoration-color")
                        .is_some()));
        let width = style.link_width_for(external, hover, self.em);
        if width <= 0. || !style.link_underline(external, hover).unwrap_or(default) {
            self.line = None;
        } else if let Some(line) = &mut self.line {
            if !missing || line.color.is_none() {
                line.color = style.link_line_color(external, hover).map(|value| {
                    let color = rgba(value);
                    if missing {
                        missing_color(&style, color)
                    } else {
                        color
                    }
                    .into()
                });
            }
            line.thickness = px(width);
            line.wavy = style.link_line(external, hover, missing).0;
        }
        self
    }

    fn apply<T: Styled>(self, mut el: T) -> T {
        if let Some(weight) = self.weight {
            el = el.font_weight(weight);
        }
        el.text_style().underline = self.line;
        el.text_color(self.color)
    }
}

pub(crate) fn themed_link(
    el: Stateful<Div>,
    theme: &Colors,
    light: bool,
    external: bool,
    missing: bool,
    accent: Rgba,
    em: f32,
) -> Stateful<Div> {
    let paint = LinkPaint::new(theme, light, external, missing, accent, em);
    let normal = paint.state(theme, light, external, missing, false, false);
    let over = paint.state(theme, light, external, missing, true, true);
    let (mut normal, mut over) = (normal, over);
    let mut el = el;
    let style = theme.tasks(light);
    let pattern = style.link_line(external, false, missing).1;
    let hover_pattern = style.link_line(external, true, missing).1;
    if pattern.is_some() || hover_pattern.is_some() {
        let line = pattern.and_then(|p| normal.line.take().map(|line| (line, p)));
        let hover_line = hover_pattern.and_then(|p| over.line.take().map(|line| (line, p)));
        el = el.relative().child(
            canvas(
                |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
                move |bounds, hitbox, w, _| {
                    let (line, color) = if hitbox.is_hovered(w) {
                        (hover_line, over.color)
                    } else {
                        (line, normal.color)
                    };
                    if let Some((line, pattern)) = line {
                        let height = line.thickness.min(bounds.size.height);
                        let pos = point(bounds.origin.x, bounds.bottom() - height);
                        crate::note_path::border::paint_line(
                            Bounds::new(pos, size(bounds.size.width, height)),
                            pattern,
                            line.color.map(Rgba::from).unwrap_or(color),
                            w,
                        );
                    }
                },
            )
            .absolute()
            .inset_0(),
        );
    }
    normal.apply(el).hover(move |el| {
        let el = over.apply(el);
        if over.line.is_some() {
            el
        } else {
            el.text_decoration_0()
        }
    })
}

pub(crate) fn property_link(
    el: Stateful<Div>,
    light: bool,
    external: bool,
    missing: bool,
    accent: Rgba,
    em: f32,
) -> Stateful<Div> {
    COLORS.with_borrow(|theme| themed_link(el, theme, light, external, missing, accent, em))
}

pub(crate) type Pattern = (gpui_component::input::UnderlinePattern, Pixels, Hsla);

pub(crate) fn link_style(
    light: bool,
    target: &str,
    source: Option<(&Vault, &str)>,
    fallback: Rgba,
    hovered: bool,
    underline: bool,
    em: f32,
) -> (HighlightStyle, Option<Pattern>) {
    let (mut style, pattern) = link_paint(light, target, source, fallback, hovered, underline, em);
    let custom = pattern
        .and_then(crate::note_path::border::underline_pattern)
        .and_then(|pattern| {
            let line = style.underline.take()?;
            Some((pattern, line.thickness, line.color.or(style.color)?))
        });
    (style, custom)
}

pub(crate) fn link_paint(
    light: bool,
    target: &str,
    source: Option<(&Vault, &str)>,
    fallback: Rgba,
    hovered: bool,
    underline: bool,
    em: f32,
) -> (HighlightStyle, Option<vault::theme_colors::BorderStyle>) {
    let external = external_link(target);
    COLORS.with_borrow(|theme| {
        let missing = !external
            && theme.styles_missing_links(light)
            && source.is_some_and(|(v, from)| v.unresolved_note_link(from, target));
        let paint = LinkPaint::new(theme, light, external, missing, fallback, em)
            .state(theme, light, external, missing, hovered, underline);
        let pattern = if paint.line.is_some() {
            theme.tasks(light).link_line(external, hovered, missing).1
        } else {
            None
        };
        (
            HighlightStyle {
                color: Some(paint.color.into()),
                font_weight: paint.weight,
                underline: paint.line,
                ..Default::default()
            },
            pattern,
        )
    })
}

// Resolve the same logical cells across wrapping bands, excerpts and card pages.
#[derive(Clone, Copy)]
pub(crate) struct TablePalette {
    pub text: Option<Rgba>,
    pub border: Option<Rgba>,
    pub hover: Option<Rgba>,
    background: Option<Rgba>,
    alternate_column: Option<Rgba>,
}

impl TablePalette {
    pub(crate) const GRID_HOVER_ALPHA: f32 = 0.25;
    pub(crate) const GRID_SELECTION_ALPHA: f32 = 0.35;

    pub fn row(light: bool, row: &vault::MarkdownRow) -> Self {
        let header = row.row == row.header;
        // The delimiter occupies a physical row between the header and the first data row.
        let alternate = !header && !row.divider() && (row.row - row.header) % 2 == 1;
        Self::resolve(header, alternate, |name| get(light, name))
    }

    pub(crate) fn resolve(
        header: bool,
        alternate: bool,
        css: impl Fn(&str) -> Option<Rgba>,
    ) -> Self {
        let text = if header {
            css("--table-header-color")
        } else {
            None
        }
        .or_else(|| css("--table-text-color"));
        let border = if header {
            css("--table-header-border-color")
        } else {
            None
        }
        .or_else(|| css("--table-border-color"));
        let background = if header {
            css("--table-header-background")
        } else if alternate {
            css("--table-row-alt-background")
        } else {
            None
        }
        .or_else(|| css("--table-background"));
        let hover = if header {
            css("--table-header-background-hover")
        } else if alternate {
            css("--table-row-alt-background-hover").or_else(|| css("--table-row-background-hover"))
        } else {
            css("--table-row-background-hover")
        };
        Self {
            text,
            border,
            background,
            hover,
            alternate_column: if header {
                None
            } else {
                css("--table-column-alt-background")
            },
        }
    }

    pub fn cell(&self, column: usize) -> Option<Rgba> {
        if column % 2 == 1 {
            self.alternate_column.or(self.background)
        } else {
            self.background
        }
    }
}
