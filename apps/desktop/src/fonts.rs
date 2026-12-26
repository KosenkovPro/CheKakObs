//! GPUI understands its virtual system family. SVG renderers need a real face.
use std::sync::OnceLock;

pub(crate) const UI: &str = if cfg!(windows) {
    "Segoe UI"
} else {
    ".SystemUIFont"
};
static MONO: OnceLock<String> = OnceLock::new();

pub(crate) fn init(cx: &gpui::App) {
    if cfg!(target_os = "linux") {
        MONO.get_or_init(|| {
            let names = cx.text_system().all_font_names();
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
    if cfg!(windows) {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        MONO.get().map(String::as_str).unwrap_or("monospace")
    }
}

pub(crate) fn note(fixed: bool) -> &'static str {
    if fixed { mono() } else { UI }
}

pub(crate) fn label(fixed: bool) -> &'static str {
    if fixed || cfg!(windows) {
        note(fixed)
    } else {
        "Системный"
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
