//! Decode a limited subset of user-supplied CSS. No file, network or script access.
use cssparser::{Delimiter, ParseError, Parser};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const VARIABLES: [&str; 84] = [
    "--callout-color",
    "--background-primary",
    "--background-secondary",
    "--text-normal",
    "--text-muted",
    "--text-faint",
    "--text-error",
    "--caret-color",
    "--list-marker-color",
    "--list-marker-color-hover",
    "--list-marker-color-collapsed",
    "--indentation-guide-color",
    "--indentation-guide-color-active",
    "--background-modifier-hover",
    "--background-modifier-active-hover",
    "--background-modifier-border",
    "--text-accent",
    "--text-selection",
    "--interactive-accent",
    "--h1-color",
    "--h2-color",
    "--h3-color",
    "--h4-color",
    "--h5-color",
    "--h6-color",
    "--inline-title-color",
    "--bold-color",
    "--italic-color",
    "--text-highlight-bg",
    "--code-normal",
    "--code-background",
    "--tag-color",
    "--tag-background",
    "--link-color",
    "--link-external-color",
    "--table-header-color",
    "--table-header-background",
    "--table-border-color",
    "--table-text-color",
    "--table-background",
    "--table-header-border-color",
    "--table-column-alt-background",
    "--table-row-alt-background",
    "--table-header-background-hover",
    "--table-row-background-hover",
    "--table-row-alt-background-hover",
    "--table-selection",
    "--table-selection-border-color",
    "--table-drag-handle-background",
    "--table-drag-handle-background-active",
    "--table-drag-handle-color",
    "--table-drag-handle-color-active",
    "--table-add-button-background",
    "--table-add-button-border-color",
    "--hr-color",
    "--checklist-done-color",
    "--checkbox-marker-color",
    "--checkbox-color",
    "--checkbox-color-hover",
    "--checkbox-border-color",
    "--checkbox-border-color-hover",
    "--nav-heading-color",
    "--nav-heading-color-hover",
    "--nav-heading-color-collapsed",
    "--nav-heading-color-collapsed-hover",
    "--nav-heading-color-colapsed-hover",
    "--nav-item-color",
    "--nav-item-color-hover",
    "--nav-item-color-active",
    "--nav-item-color-selected",
    "--nav-item-color-highlighted",
    "--nav-item-background-hover",
    "--nav-item-background-active",
    "--nav-item-background-selected",
    "--nav-indentation-guide-color",
    "--nav-collapse-icon-color",
    "--nav-collapse-icon-color-collapsed",
    "--tab-container-background",
    "--tab-background-active",
    "--tab-divider-color",
    "--tab-text-color",
    "--tab-text-color-active",
    "--tab-text-color-focused",
    "--tab-text-color-focused-active",
];
// Store a selector/property pair separately from custom properties. Never
// emit user-provided selectors or arbitrary declarations during export.
pub const ACTIVE_LINE: &str = ".cm-activeLine / background-color";
pub const ACTIVE_GUTTER: &str = ".cm-activeLineGutter / background-color";
pub const ACTIVE_NUMBER: &str = ".cm-activeLineGutter / color";
pub const GUTTER: &str = ".cm-gutters / background-color";
pub const NUMBER: &str = ".cm-lineNumbers / color";
pub const CURSOR: &str = ".cm-cursor / border-left-color";
const RULES: [&str; 6] = [
    ACTIVE_LINE,
    ACTIVE_GUTTER,
    ACTIVE_NUMBER,
    GUTTER,
    NUMBER,
    CURSOR,
];

pub fn keys<'a>() -> impl Iterator<Item = &'a str> {
    VARIABLES.into_iter().chain(RULES).map(|key| -> &'a str { key })
}

mod inline_svg;
pub use inline_svg::{CalloutIcon, InlineSvg};
mod callout_styles;
pub use typed_lucide::Icon as LucideIcon;
pub use callout_styles::{ICON, default_icon, CalloutStyles, CALLOUT_STYLE_KEYS, callout_style_key};
mod callouts;
pub use callouts::LIMIT as CALLOUT_LIMIT;
mod tasks;
pub use tasks::{BULLET_BORDER, BULLET_TRANSFORM, DECORATION, NUMBERED, TASK_KEYS, TaskStyle};

type Palette = BTreeMap<String, u32>;
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colors {
    pub light: Palette,
    pub dark: Palette,
    #[serde(default, skip_serializing_if = "TaskStyle::is_empty")]
    pub light_tasks: TaskStyle,
    #[serde(default, skip_serializing_if = "TaskStyle::is_empty")]
    pub dark_tasks: TaskStyle,
    #[serde(default, skip_serializing_if = "CalloutStyles::is_empty")]
    #[serde(alias = "light_borders")]
    pub light_callouts: CalloutStyles,
    #[serde(default, skip_serializing_if = "CalloutStyles::is_empty")]
    #[serde(alias = "dark_borders")]
    pub dark_callouts: CalloutStyles,
}
impl Colors {
    pub fn to_css(&self) -> String {
        use std::fmt::Write;
        let mut css = String::new();
        for (selector, palette, tasks, borders) in [
            (".theme-light", &self.light, self.light_tasks, &self.light_callouts),
            (".theme-dark", &self.dark, self.dark_tasks, &self.dark_callouts),
        ] {
            if palette.is_empty() && tasks.is_empty() && borders.is_empty() {
                continue;
            }
            let _ = writeln!(css, "{selector} {{");
            for key in VARIABLES {
                if let Some(value) = palette.get(key) {
                    let _ = writeln!(css, "  {key}: #{value:08x};");
                }
            }
            for key in TASK_KEYS {
                if let Some(value) = tasks.css(key) {
                    let _ = writeln!(css, "  {key}: {value};");
                }
            }
            for key in CALLOUT_STYLE_KEYS {
                if let Some(value) = borders.css(key) {
                    let _ = writeln!(css, "  {key}: {value};");
                }
            }
            css.push_str("}\n");
            for key in borders.keys() {
                if let Some((target, property)) = key.split_once(" / ")
                    && let Some(value) = borders.css(key) {
                    let _ = writeln!(css, "{selector} {target} {{ {property}: {value}; }}");
                }
            }
            for key in RULES.into_iter().chain(palette.keys().map(String::as_str).filter(|k|callouts::allowed(k))) {
                if let Some(value) = palette.get(key) {
                    let (target, property) = key.split_once(" / ").unwrap();
                    let _ = writeln!(css, "{selector} {target} {{ {property}: #{value:08x}; }}");
                }
            }
        }
        css
    }
    pub fn is_empty(&self) -> bool {
        self.light.is_empty()
            && self.dark.is_empty()
            && self.light_tasks.is_empty()
            && self.dark_tasks.is_empty()
            && self.light_callouts.is_empty() && self.dark_callouts.is_empty()
    }
    pub fn tasks(&self, light: bool) -> TaskStyle {
        if light {
            self.light_tasks
        } else {
            self.dark_tasks
        }
    }
    pub fn get(&self, light: bool, key: &str) -> Option<u32> {
        (if light { &self.light } else { &self.dark })
            .get(key)
            .copied()
    }
}
#[derive(Default)]
pub struct Import {
    pub colors: Colors,
    pub skipped_rules: usize,
    pub issues: Vec<Issue>,
}
#[derive(Clone, Serialize)]
pub struct Issue {
    pub mode: &'static str,
    pub variable: String,
    pub reason: &'static str,
}
type Vars = BTreeMap<String, ((bool, u8), String)>;
type Error = ParseError<()>;

fn raw<'i>(p: &mut Parser<'i>) -> Result<&'i str, Error> {
    let start = p.position();
    while p.next_including_whitespace_and_comments().is_ok() {}
    let mut text = p.slice_from(start).trim();
    while let Some(rest) = text
        .strip_prefix("/*")
        .and_then(|v| v.split_once("*/").map(|(_, r)| r))
    {
        text = rest.trim_start();
    }
    while let Some(rest) = text
        .strip_suffix("*/")
        .and_then(|v| v.rsplit_once("/*").map(|(r, _)| r))
    {
        text = rest.trim_end();
    }
    Ok(text)
}

fn selectors(text: &str) -> [u8; 2] {
    let mut scores = [0; 2];
    for s in text.split(',').map(str::trim) {
        let rank = match s {
            "body" | "html" => [1, 1],
            ":root" => [2, 2],
            ".theme-light" => [2, 0],
            ".theme-dark" => [0, 2],
            "body.theme-light" | "html.theme-light" => [3, 0],
            "body.theme-dark" | "html.theme-dark" => [0, 3],
            _ => continue,
        };
        for i in 0..2 {
            scores[i] = scores[i].max(rank[i]);
        }
    }
    scores
}

// Match only complete, known descendants. Unknown ancestors must not turn
// scoped rules (for example a plugin's own editor) into global colors.
fn editor_rules(text: &str) -> Vec<(&'static str, [u8; 2])> {
    let mut scores = [[0u8; 2]; RULES.len()];
    for selector in text.split(',') {
        let mut words = selector.split_ascii_whitespace().peekable();
        let mut rank = [1u8, 1];
        if let Some(first) = words.peek() {
            let mode = selectors(first);
            if mode != [0, 0] {
                rank = mode.map(|r| match r {
                    0 => 0,
                    1 => 2,
                    2 => 5,
                    _ => 6,
                });
                words.next();
            }
        }
        let mut specificity = 0;
        if let Some(&wrapper @ (".markdown-source-view.mod-cm6" | ".markdown-source-view")) =
            words.peek()
        {
            specificity += wrapper.matches('.').count() as u8 * 4;
            words.next();
        }
        let focused = matches!(
            words.peek(),
            Some(&".cm-editor.cm-focused" | &".cm-focused")
        );
        if let Some(&wrapper @ (".cm-editor" | ".cm-editor.cm-focused" | ".cm-focused")) =
            words.peek()
        {
            specificity += wrapper.matches('.').count() as u8 * 4;
            words.next();
        }
        if words.peek() == Some(&".cm-scroller") {
            words.next();
            specificity += 4;
        }
        let Some(first) = words.next() else { continue };
        let target = match (first, words.next()) {
            (".cm-lineNumbers", Some(".cm-gutterElement")) => {
                specificity += 4;
                ".cm-lineNumbers"
            }
            (".cm-lineNumbers", Some(".cm-activeLineGutter")) => {
                specificity += 4;
                ".cm-activeLineGutter"
            }
            (target, None) => target,
            _ => continue,
        };
        if words.next().is_some()
            || (focused
                && !matches!(
                    target,
                    ".cm-activeLine" | ".cm-activeLineGutter" | ".cm-cursor"
                ))
        {
            continue;
        }
        for (key, score) in RULES.iter().zip(&mut scores) {
            if key.split_once(" / ").unwrap().0 == target {
                for (out, base) in score.iter_mut().zip(rank) {
                    if base != 0 {
                        *out = (*out).max(base + specificity);
                    }
                }
            }
        }
    }
    RULES
        .into_iter()
        .zip(scores)
        .filter(|(_, s)| *s != [0, 0])
        .collect()
}

fn declarations<'i>(
    p: &mut Parser<'i>,
    scores: [u8; 2],
    rules: &[(&str, [u8; 2])],
    panels: &[(String, [u8; 2])],
    vars: &mut [Vars; 2],
) -> Result<(), Error> {
    while !p.is_exhausted() {
        p.parse_until_after(Delimiter::Semicolon, |v| -> Result<(), Error> {
            let Ok(key) = v.try_parse(|p| p.expect_ident_cloned()) else {
                raw(v)?;
                return Ok(());
            };
            if key.len() > 128 || v.try_parse(|p| p.expect_colon()).is_err() {
                raw(v)?;
                return Ok(());
            }
            let value = raw(v)?;
            let (important, value) = match value.strip_suffix("!important") {
                Some(s) => (true, s.trim()),
                None => (false, value),
            };
            // Reject overlong icon declarations in both scoped and root rules
            // without multiplying their contents across a list of selectors.
            let value = if key == ICON && value.len() > 4096 { "invalid()" } else { value };
            let mut store = |name: &str, ranks: [u8; 2]| {
                for (map, score) in vars.iter_mut().zip(ranks) {
                    let rank = (important, score);
                    if score != 0 && map.get(name).is_none_or(|(prev, _)| *prev <= rank) {
                        map.insert(name.to_owned(), (rank, value.to_owned()));
                    }
                }
            };
            if key.starts_with("--") {
                store(&key, scores);
                if value.len() <= 4096 && (key == "--callout-color" || CALLOUT_STYLE_KEYS.contains(&key.as_ref())) {
                    for (name, ranks) in panels {
                        let target = name.split_once(" / ").unwrap().0;
                        store(&format!("{target} / {key}"), *ranks);
                    }
                }
            } else {
                for &(name, ranks) in rules {
                    let property = name.split_once(" / ").unwrap().1;
                    if key.eq_ignore_ascii_case(property)
                        || (property == "background-color"
                            && key.eq_ignore_ascii_case("background"))
                    {
                        store(name, ranks);
                    }
                }
            }
            Ok(())
        })?;
    }
    Ok(())
}

mod expressions;

pub fn supports_alpha(key: &str) -> bool {
    matches!(
        key,
        ACTIVE_LINE
            | ACTIVE_GUTTER
            | ACTIVE_NUMBER
            | NUMBER
            | "--background-modifier-hover"
            | "--background-modifier-active-hover"
            | "--background-modifier-border"
            | "--indentation-guide-color"
            | "--indentation-guide-color-active"
            | "--list-marker-color"
            | "--list-marker-color-hover"
            | "--list-marker-color-collapsed"
            | "--text-faint"
            | "--text-selection"
            | "--text-highlight-bg"
            | "--tag-background"
            | "--table-header-background"
            | "--table-border-color"
            | "--checkbox-marker-color"
            | "--checkbox-color"
            | "--checkbox-color-hover"
            | "--checkbox-border-color"
            | "--checkbox-border-color-hover"
            | "--table-text-color"
            | "--table-background"
            | "--table-header-border-color"
            | "--table-column-alt-background"
            | "--table-row-alt-background"
            | "--table-header-background-hover"
            | "--table-row-background-hover"
            | "--table-row-alt-background-hover"
            | "--table-selection"
            | "--table-selection-border-color"
            | "--table-drag-handle-background"
            | "--table-drag-handle-background-active"
            | "--table-drag-handle-color"
            | "--table-drag-handle-color-active"
            | "--table-add-button-background"
            | "--table-add-button-border-color"
            | "--nav-heading-color"
            | "--nav-heading-color-hover"
            | "--nav-heading-color-collapsed"
            | "--nav-heading-color-collapsed-hover"
            | "--nav-heading-color-colapsed-hover"
            | "--nav-item-color"
            | "--nav-item-color-hover"
            | "--nav-item-color-active"
            | "--nav-item-color-selected"
            | "--nav-item-color-highlighted"
            | "--nav-item-background-hover"
            | "--nav-item-background-active"
            | "--nav-item-background-selected"
            | "--nav-indentation-guide-color"
            | "--nav-collapse-icon-color"
            | "--nav-collapse-icon-color-collapsed"
            | "--tab-divider-color"
            | "--hr-color"
            | "--code-background"
    )
}

pub fn parse(source: &str) -> Result<Import, &'static str> {
    if source.len() > 512 * 1024 {
        return Err("CSS exceeds 512 KiB");
    }
    let mut p = Parser::new(source.trim_start_matches('\u{feff}'));
    let mut vars = [Vars::new(), Vars::new()];
    let mut result = Import::default();
    while !p.is_exhausted() {
        let selector = p
            .parse_until_before(Delimiter::CurlyBracketBlock | Delimiter::Semicolon, raw)
            .map_err(|_| "Invalid selector")?;
        if p.try_parse(|p| p.expect_semicolon()).is_ok() {
            result.skipped_rules += 1;
            continue;
        }
        p.expect_curly_bracket_block()
            .map_err(|_| "Expected CSS block")?;
        let scores = selectors(selector);
        let rules = editor_rules(selector);
        let panels = callouts::rules(selector);
        if panels.len() > CALLOUT_LIMIT {return Err("Too many callout selectors")}
        if scores == [0, 0] && rules.is_empty() && panels.is_empty() {
            p.parse_nested_block(raw).map_err(|_| "Invalid rule")?;
            result.skipped_rules += 1;
            continue;
        }
        p.parse_nested_block(|p| declarations(p, scores, &rules, &panels, &mut vars))
            .map_err(|_| "Invalid declarations")?;
    }
    for (mode, (map, out)) in ["light", "dark"].into_iter().zip(
        vars.iter()
            .zip([&mut result.colors.light, &mut result.colors.dark]),
    ) {
        let extra = map.keys().map(String::as_str).filter(|k|callouts::allowed(k)).collect::<Vec<_>>();
        if extra.len()>CALLOUT_LIMIT {return Err("Too many callout selectors")}
        for key in keys().chain(extra) {
            if !map.contains_key(key) {
                continue;
            }
            // An important rule on the element outranks an ordinary typed
            // rule. A root variable is only inherited, regardless of priority.
            if callouts::allowed(key) && key != callouts::DEFAULT
                && map.get(callouts::DEFAULT).is_some_and(|(rank, _)| *rank > map[key].0)
            {
                continue;
            }
            match expressions::resolve(key, map) {
                Ok(color) if color & 255 == 255 || supports_alpha(key) => {
                    out.insert(key.to_owned(), color);
                }
                other => result.issues.push(Issue {
                    mode,
                    variable: key.to_owned(),
                    reason: other.err().unwrap_or("alphaNotSupported"),
                }),
            }
        }
    }
    for (mode, map, style) in [
        ("light", &vars[0], &mut result.colors.light_tasks),
        ("dark", &vars[1], &mut result.colors.dark_tasks),
    ] {
        for key in TASK_KEYS {
            if map.contains_key(key)
                && let Err(reason) =
                    expressions::expanded(key, map).and_then(|v| style.set(key, &v))
            {
                result.issues.push(Issue {
                    mode,
                    variable: key.to_owned(),
                    reason,
                });
            }
        }
    }
    result.colors.light_callouts.parse("light",&vars[0],&mut result.issues);
    result.colors.dark_callouts.parse("dark",&vars[1],&mut result.issues);
    if result.colors.selector_count()>CALLOUT_LIMIT {return Err("Too many callout selectors")}
    Ok(result)
}
