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
pub(crate) fn link(light: bool, target: &str, fallback: Rgba) -> Rgba {
    let base = color(light, "--link-color", fallback);
    if target.split_once(':').is_some_and(|(scheme, _)| {
        matches!(
            scheme.to_ascii_lowercase().as_str(),
            "http" | "https" | "mailto" | "ftp" | "tel"
        )
    }) {
        color(light, "--link-external-color", base)
    } else {
        base
    }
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
