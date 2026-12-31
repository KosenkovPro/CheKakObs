//! GPUI understands its virtual system family. SVG renderers need a real face.
use std::sync::OnceLock;

const UI: &str = if cfg!(windows) {
    "Segoe UI"
} else {
    ".SystemUIFont"
};
static MONO: OnceLock<String> = OnceLock::new();

static INSTALLED: OnceLock<Vec<String>> = OnceLock::new();
thread_local! {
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
pub(crate) fn configure(a: &vault::Appearance) {
    FAMILIES.set(Family::ALL.map(|f| resolve(f.current(a)).filter(|n| !n.is_empty())));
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
    if let Some(name) = FAMILIES.get()[2] {
        return name;
    }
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
