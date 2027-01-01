//! GPUI understands its virtual system family. SVG renderers need a real face.
use std::sync::OnceLock;

const UI: &str = if cfg!(windows) {
    "Segoe UI"
} else {
    ".SystemUIFont"
};
static MONO: OnceLock<String> = OnceLock::new();

pub(crate) type HeadingFont = (&'static str, gpui::FontFallbacks);
static INSTALLED: OnceLock<Vec<String>> = OnceLock::new();
thread_local! {
    static HEADINGS: std::cell::RefCell<[Option<HeadingFont>; 6]> = Default::default();
    static FALLBACKS: std::cell::RefCell<[gpui::FontFallbacks; 3]> = Default::default();
    static WEIGHTS: std::cell::Cell<[u32; 4]> = const { std::cell::Cell::new([0; 4]) };
    static GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    // All GPUI windows share the application appearance on the UI thread.
    static FAMILIES: std::cell::Cell<[Option<&'static str>; 3]> = const {std::cell::Cell::new([None;3])};
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Family {
    Interface,
    Text,
    Code,
}
impl Family {
    pub(crate) const ALL: [Self; 3] = [Self::Interface, Self::Text, Self::Code];
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Interface => "interfaceFontFamily",
            Self::Text => "textFontFamily",
            Self::Code => "monospaceFontFamily",
        }
    }
    pub(crate) fn label(self, l: vault::UiLanguage) -> &'static str {
        match self {
            Self::Interface => l.text("Интерфейс", "Interface"),
            Self::Text => l.text("Текст заметки", "Note text"),
            Self::Code => l.text("Код и моноширинный текст", "Code and monospace text"),
        }
    }
    fn index(self) -> usize {
        match self {
            Self::Interface => 0,
            Self::Text => 1,
            Self::Code => 2,
        }
    }
    pub(crate) fn order(self, a: &vault::Appearance) -> &[String] {
        &a.font_orders[self.index()]
    }
    pub(crate) fn current(self, a: &vault::Appearance) -> &str {
        if let Some(name) = self.order(a).iter().find_map(|name| resolve(name)) {
            return name;
        }
        match self {
            Self::Interface => &a.interface_font,
            Self::Text => &a.text_font,
            Self::Code => &a.code_font,
        }
    }
    pub(crate) fn import(self, a: &mut vault::Appearance, name: &str, order: &[String]) {
        self.set(a, name);
        a.font_orders[self.index()] = order.to_vec();
    }
    pub(crate) fn set(self, a: &mut vault::Appearance, name: &str) {
        a.font_orders[self.index()].clear();
        match self {
            Self::Interface => a.interface_font = name.into(),
            Self::Text => {
                a.text_font = name.into();
                a.mono = false;
            }
            Self::Code => a.code_font = name.into(),
        }
    }
}
pub(crate) fn installed() -> &'static [String] {
    INSTALLED.get().map(Vec::as_slice).unwrap_or_default()
}
pub(crate) fn matching(query: &str) -> Vec<&'static str> {
    let query = query.trim().to_lowercase();
    installed()
        .iter()
        .filter(|name| query.is_empty() || name.to_lowercase().contains(&query))
        .map(String::as_str)
        .collect()
}
pub(crate) fn resolve(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return Some("");
    }
    if name.len() > 256 || name.trim().is_empty() {
        return None;
    }
    let lower = name.trim().to_lowercase();
    installed()
        .binary_search_by(|s| s.to_lowercase().cmp(&lower))
        .ok()
        .map(|i| installed()[i].as_str())
}
/// Resolve an ordered family list without loading any font data from the
/// supplied text. Count only candidates preceding the selected family.
pub(crate) fn from_list(value: &str) -> Option<(Option<&'static str>, usize, Vec<String>)> {
    if value.len() > 4096 || value.chars().any(char::is_control) {
        return None;
    }
    if let Some(name) = resolve(value) {
        return Some((Some(name), 0, Vec::new()));
    }
    let mut order = Vec::new();
    let mut skipped = 0;
    let mut selected = None;
    let mut rest = value.trim();
    while !rest.is_empty() {
        let (candidate, tail) = if let Some(quote @ ('\'' | '"')) = rest.chars().next() {
            let mut family = String::new();
            let mut chars = rest[1..].chars();
            loop {
                match chars.next()? {
                    c if c == quote => break,
                    '\\' => family.push(chars.next()?),
                    c => family.push(c),
                }
            }
            (family, chars.as_str().trim_start())
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            (rest[..end].trim().to_owned(), &rest[end..])
        };
        let name = candidate.trim();
        if !name.is_empty() {
            if selected.is_none() {
                selected = resolve(name);
                if selected.is_none() {
                    skipped += 1;
                }
            }
            order.push(name.to_owned());
        }
        if tail.is_empty() {
            break;
        }
        rest = tail.strip_prefix(',')?.trim_start();
    }
    if !vault::Appearance::valid_font_order(&order) {
        return None;
    }
    if order.len() < 2 {
        order.clear();
    }
    Some((selected, skipped, order))
}
fn fallback_names<'a>(
    primary: Option<&str>,
    resolved: impl Iterator<Item = &'a str>,
) -> Vec<String> {
    let mut names = Vec::new();
    for family in resolved {
        if !family.is_empty() && Some(family) != primary && !names.iter().any(|name| name == family)
        {
            names.push(family.to_owned());
        }
    }
    names
}

fn theme_face(face: &vault::theme_colors::Face) -> Option<&'static str> {
    use vault::theme_colors::Face;
    let Face::Generic(name) = face else {
        return resolve(face.name());
    };
    let candidates: &[&str] = match name.as_str() {
        "monospace" | "ui-monospace" => return Some(default_mono()),
        "system-ui" | "sans-serif" | "ui-sans-serif" | "ui-rounded" => return Some(UI),
        "serif" | "ui-serif" => &[
            "Times New Roman",
            "Times",
            "Liberation Serif",
            "DejaVu Serif",
            "Noto Serif",
        ],
        "emoji" => &["Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji"],
        "math" => &["Cambria Math", "STIX Two Math", "DejaVu Math TeX Gyre"],
        "cursive" => &["Apple Chancery", "Comic Sans MS", "URW Chancery L"],
        "fantasy" => &["Impact", "Papyrus", "Copperplate"],
        "fangsong" => &["FangSong", "STFangsong"],
        _ => return None,
    };
    candidates.iter().find_map(|name| resolve(name))
}

impl Family {
    pub(crate) fn theme_key(self) -> &'static str {
        vault::theme_colors::FONT_KEYS[self.index()]
    }

    pub(crate) fn theme_faces(
        self,
        colors: &vault::theme_colors::Colors,
        light: bool,
    ) -> impl Iterator<Item = &'static str> {
        colors
            .font_stack(light, self.theme_key())
            .iter()
            .filter_map(theme_face)
    }

    pub(crate) fn effective(self) -> &'static str {
        match self {
            Self::Interface => ui(),
            Self::Text => note(false),
            Self::Code => mono(),
        }
    }
}

pub(crate) fn theme_names(
    colors: &vault::theme_colors::Colors,
    light: bool,
    key: &str,
) -> Vec<&'static str> {
    colors
        .font_stack(light, key)
        .iter()
        .filter_map(theme_face)
        .collect()
}

pub(crate) fn resolve_heading(
    colors: &vault::theme_colors::Colors,
    light: bool,
    level: usize,
) -> Option<HeadingFont> {
    let mut faces = colors
        .heading_font_stack(light, level)
        .iter()
        .filter_map(theme_face);
    let primary = faces.next()?;
    Some((
        primary,
        gpui::FontFallbacks::from_fonts(fallback_names(Some(primary), faces)),
    ))
}

pub(crate) fn heading(level: usize) -> Option<HeadingFont> {
    HEADINGS.with_borrow(|fonts| fonts.get(level.checked_sub(1)?).cloned().flatten())
}

pub(crate) fn configure(a: &vault::Appearance) {
    let headings = std::array::from_fn(|i| resolve_heading(&a.theme_colors, a.light, i + 1));
    let headings_changed = HEADINGS.with_borrow_mut(|current| {
        if *current == headings {
            return false;
        }
        *current = headings;
        true
    });
    let families = Family::ALL.map(|f| {
        resolve(f.current(a))
            .filter(|n| !n.is_empty())
            .or_else(|| f.theme_faces(&a.theme_colors, a.light).next())
    });
    let fallbacks = Family::ALL.map(|f| {
        let names = fallback_names(
            families[f.index()],
            f.order(a)
                .iter()
                .filter_map(|s| resolve(s))
                .chain(f.theme_faces(&a.theme_colors, a.light)),
        );
        gpui::FontFallbacks::from_fonts(names)
    });
    let changed = FALLBACKS.with_borrow_mut(|current| {
        if *current == fallbacks {
            return false;
        }
        *current = fallbacks;
        true
    });
    let style = a.theme_colors.tasks(a.light);
    let weights = [
        style.body_weight(),
        style.semibold_weight(),
        style.strong_weight(style.body_weight()),
        style.strong_weight(style.semibold_weight()),
    ]
    .map(f32::to_bits);
    let weight_changed = WEIGHTS.replace(weights) != weights;
    if FAMILIES.replace(families) != families || changed || weight_changed || headings_changed {
        GENERATION.set(GENERATION.get().wrapping_add(1));
    }
}

pub(crate) fn generation() -> u64 {
    GENERATION.get()
}

impl Family {
    pub(crate) fn body(fixed: bool) -> Self {
        if fixed { Self::Code } else { Self::Text }
    }

    pub(crate) fn fallbacks(self) -> gpui::FontFallbacks {
        FALLBACKS.with_borrow(|families| families[self.index()].clone())
    }

    fn style<T: gpui::Styled>(self, mut element: T, primary: &'static str) -> T {
        // Explicitly clear any inherited interface list when entering a note
        // or a code block. Leave weight, italic and font features untouched.
        element.text_style().font_fallbacks = Some(self.fallbacks());
        element.font_family(primary)
    }
}

pub(crate) fn ui_style<T: gpui::Styled>(element: T) -> T {
    Family::Interface.style(element, ui())
}

pub(crate) fn code_style<T: gpui::Styled>(element: T) -> T {
    Family::Code.style(element, mono())
}

pub(crate) fn note_style<T: gpui::Styled>(fixed: bool) -> impl FnOnce(T) -> T {
    move |element| {
        Family::body(fixed)
            .style(element, note(fixed))
            .font_weight(crate::reading::colors::note_weight())
    }
}
pub(crate) fn ui() -> &'static str {
    FAMILIES.get()[0].unwrap_or(UI)
}
pub(crate) fn init(cx: &gpui::App) {
    let names = INSTALLED.get_or_init(|| {
        let mut names = cx.text_system().all_font_names();
        names.retain(|n| {
            !n.trim().is_empty()
                && n.len() <= 256
                && !n.starts_with('@')
                && !n.chars().any(|c| {
                    c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                })
        });
        names.sort_by_cached_key(|s| s.to_lowercase());
        names.dedup_by(|a, b| a.to_lowercase() == b.to_lowercase());
        names
    });
    if cfg!(target_os = "linux") {
        MONO.get_or_init(|| {
            [
                "DejaVu Sans Mono",
                "Liberation Mono",
                "Noto Sans Mono",
                "Ubuntu Mono",
                "Cousine",
                "Source Code Pro",
                "JetBrains Mono",
            ]
            .iter()
            .find_map(|family| names.iter().find(|name| name.eq_ignore_ascii_case(family)))
            .or_else(|| {
                names
                    .iter()
                    .find(|name| name.to_lowercase().contains("mono"))
            })
            .cloned()
            .unwrap_or_else(|| "monospace".into())
        });
    }
}

pub(crate) fn mono() -> &'static str {
    FAMILIES.get()[2].unwrap_or_else(default_mono)
}

fn default_mono() -> &'static str {
    if cfg!(windows) {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        MONO.get().map(String::as_str).unwrap_or("monospace")
    }
}

pub(crate) fn note(fixed: bool) -> &'static str {
    if fixed {
        mono()
    } else {
        FAMILIES.get()[1].unwrap_or(UI)
    }
}

pub(crate) fn svg_face(db: &resvg::usvg::fontdb::Database) -> &'static str {
    [
        "Segoe UI",
        "Helvetica Neue",
        "DejaVu Sans",
        "Noto Sans",
        "Liberation Sans",
        "Arial",
        "Ubuntu",
    ]
    .into_iter()
    .find(|name| {
        db.faces()
            .any(|f| f.families.iter().any(|(family, _)| family == name))
    })
    .unwrap_or("Arial")
}

/// Shared by the rotated tab titles and background Canvas renderer.
pub(crate) fn svg_fonts() -> &'static std::sync::Arc<resvg::usvg::fontdb::Database> {
    use resvg::usvg;
    use std::sync::Arc;
    static FONTS: std::sync::OnceLock<Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        if let Some(dir) = std::env::var_os("WINDIR") {
            let dir = std::path::PathBuf::from(dir).join("Fonts");
            for file in ["segoeui.ttf", "segoeuib.ttf", "seguisb.ttf", "segoeuil.ttf"] {
                let _ = db.load_font_file(dir.join(file));
            }
        }
        if db.is_empty() {
            db.load_system_fonts();
        }
        db.set_sans_serif_family(crate::fonts::svg_face(&db));
        Arc::new(db)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_fallbacks_preserve_priority_without_repeating_primary() {
        let fonts = ["Primary", "CJK", "Primary", "", "Symbols", "CJK"];
        assert_eq!(
            fallback_names(Some("Primary"), fonts.into_iter()),
            ["CJK", "Symbols"]
        );
        assert!(fallback_names(Some("Primary"), ["Primary"].into_iter()).is_empty());
        assert_eq!(Family::body(true), Family::Code);
        assert_eq!(Family::body(false), Family::Text);
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct WidthMetrics {
    viewport: [f32; 2],
    zero: Option<f32>,
}

#[derive(Default)]
pub(crate) struct PaneWidth(std::rc::Rc<std::cell::Cell<f32>>);

impl PaneWidth {
    pub(crate) fn measure(&self, parent: gpui::Div, desk: &crate::Desk) -> gpui::Div {
        use gpui::{ParentElement, Styled};
        let a = &desk.appearance;
        let style = a.theme_colors.tasks(a.light);
        if !desk.workspace.readable
            || desk.workspace.line_width.is_some()
            || !style.file_width_needs_pane()
        {
            return parent;
        }
        let margins = style.file_margins(a.note_font());
        let width = self.0.clone();
        let probe = gpui::canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                // The absolute box spans the padding box. Mirror file_padding's horizontal insets.
                let padding =
                    margins.map_or_else(|| f32::from(w.rem_size()) * 1.5, |m| m[1] + m[3]);
                let current = (f32::from(bounds.size.width) - padding).round();
                if current.is_finite() && current > 0. && width.replace(current) != current {
                    w.on_next_frame(|w, _| w.refresh());
                }
            },
        )
        .absolute()
        .inset_0();
        parent.relative().child(probe)
    }
}

impl crate::Desk {
    pub(crate) fn note_metrics(&self, w: &gpui::Window) -> WidthMetrics {
        use gpui::px;
        let a = &self.appearance;
        let style = a.theme_colors.tasks(a.light);
        let size = a.note_font();
        let zero = style.file_width_uses_zero().then(|| {
            let mut run = w.text_style().to_run(1);
            run.font.family = note(a.mono).into();
            run.font.fallbacks = Some(Family::body(a.mono).fallbacks());
            run.font.weight = crate::reading::colors::note_weight();
            let line = w
                .text_system()
                .shape_line("0".into(), px(f32::from(size)), &[run], None);
            f32::from(line.width)
        });
        let viewport = w.viewport_size();
        WidthMetrics {
            viewport: [f32::from(viewport.width), f32::from(viewport.height)],
            zero,
        }
    }

    pub(crate) fn note_width(&self, metrics: WidthMetrics, pane: &PaneWidth) -> gpui::Length {
        use gpui::{px, relative};
        if let Some(width) = self.workspace.line_width {
            return px(f32::from(width.clamp(440, 1440))).into();
        }
        let a = &self.appearance;
        let style = a.theme_colors.tasks(a.light);
        if let Some(fraction) = style.file_width_fraction() {
            return relative(fraction).into();
        }
        let [width, height] = metrics.viewport;
        let width =
            style.file_width_in_pane(a.note_font(), width, height, metrics.zero, pane.0.get());
        px(f32::from(width.unwrap_or(760))).into()
    }
}
