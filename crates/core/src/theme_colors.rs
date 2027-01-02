//! Decode a limited subset of user-supplied CSS. No file, network or script access.
use cssparser::{Delimiter, ParseError, Parser};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The desktop OS class used by the static CSS importer and its clients.
pub const PLATFORM_CLASS: &str = if cfg!(windows) {
    "is-win"
} else if cfg!(target_os = "macos") {
    "is-mac"
} else if cfg!(target_os = "linux") {
    "is-linux"
} else {
    ""
};

pub const CODE_COLORS: [&str; 10] = [
    "--code-comment",
    "--code-function",
    "--code-important",
    "--code-keyword",
    "--code-operator",
    "--code-property",
    "--code-punctuation",
    "--code-string",
    "--code-tag",
    "--code-value",
];

pub const VARIABLES: [&str; 112] = [
    "--callout-color",
    "--status-bar-background",
    "--status-bar-border-color",
    "--status-bar-text-color",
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
    "--heading-formatting",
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
    "--link-color-hover",
    "--link-external-color-hover",
    "--link-unresolved-color",
    "--link-unresolved-decoration-color",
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
    "--blockquote-color",
    "--blockquote-border-color",
    "--blockquote-background-color",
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
    "--graph-text",
    "--graph-line",
    "--graph-node",
    "--graph-node-unresolved",
    "--graph-node-focused",
    "--graph-node-tag",
    "--graph-node-attachment",
    "--search-clear-button-color",
    "--search-icon-color",
    "--search-result-background",
    "--ribbon-background",
    "--ribbon-background-collapsed",
    "--vault-profile-color",
    "--vault-profile-color-hover",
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
    "--tab-outline-color",
    "--tab-text-color",
    "--tab-text-color-active",
    "--tab-text-color-focused",
    "--tab-text-color-focused-active",
    "--tab-text-color-focused-active-current",
    "--tab-text-color-focused-highlighted",
];
// Store a selector/property pair separately from custom properties. Never
// emit user-provided selectors or arbitrary declarations during export.
pub const ACTIVE_LINE: &str = ".cm-activeLine / background-color";
pub const ACTIVE_GUTTER: &str = ".cm-activeLineGutter / background-color";
pub const ACTIVE_NUMBER: &str = ".cm-activeLineGutter / color";
pub const GUTTER: &str = ".cm-gutters / background-color";
pub const NUMBER: &str = ".cm-lineNumbers / color";
pub const CURSOR: &str = ".cm-cursor / border-left-color";
// Import-only context for currentColor. Do not export it as a new variable.
const ROOT_INK: &str = ":root / color";
const RULES: [&str; 6] = [
    ACTIVE_LINE,
    ACTIVE_GUTTER,
    ACTIVE_NUMBER,
    GUTTER,
    NUMBER,
    CURSOR,
];

pub fn keys<'a>() -> impl Iterator<Item = &'a str> {
    VARIABLES
        .into_iter()
        .chain(CODE_COLORS)
        .chain(RULES)
        .map(|key| -> &'a str { key })
}

mod inline_svg;
pub use inline_svg::{CalloutIcon, InlineSvg};
mod callout_styles;
pub(crate) use callout_styles::icon as catalog_icon;
pub use callout_styles::{
    CALLOUT_STYLE_KEYS, CalloutStyles, ICON, callout_style_key, default_icon,
};
pub use typed_lucide::Icon as LucideIcon;
mod callouts;
pub use callouts::LIMIT as CALLOUT_LIMIT;
mod tasks;
pub use tasks::{
    BULLET_BORDER, BULLET_TRANSFORM, BorderStyle, DECORATION, FONT_WEIGHTS, HEADING_HEIGHTS,
    HEADING_SIZES, HEADING_STYLES, HEADING_WEIGHTS, InlineTitle, LINE_HEIGHT, NUMBERED, STACK_KEYS,
    StackMetrics, StackWidths, TAB_KEYS, TASK_KEYS, TITLE_HEIGHT, TITLE_KEYS, TITLE_STYLE,
    TITLE_WEIGHT, TabMetrics, TaskStyle,
};

type Palette = BTreeMap<String, u32>;
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Colors {
    #[serde(default, skip_serializing_if = "families::Families::is_empty")]
    light_fonts: families::Families,
    #[serde(default, skip_serializing_if = "families::Families::is_empty")]
    dark_fonts: families::Families,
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
    /// Apply parsed declarations in the same order for GUI and offline profile edits.
    pub fn overlay(mut self, other: Self) -> Self {
        self.light_fonts.merge(other.light_fonts);
        self.dark_fonts.merge(other.dark_fonts);
        self.light_tasks.merge(other.light_tasks);
        self.dark_tasks.merge(other.dark_tasks);
        self.light_callouts.merge(other.light_callouts);
        self.dark_callouts.merge(other.dark_callouts);
        self.light.extend(other.light);
        self.dark.extend(other.dark);
        self
    }

    pub fn to_css(&self) -> String {
        use std::fmt::Write;
        let mut css = String::new();
        for (selector, palette, tasks, borders) in [
            (
                ".theme-light",
                &self.light,
                self.light_tasks,
                &self.light_callouts,
            ),
            (
                ".theme-dark",
                &self.dark,
                self.dark_tasks,
                &self.dark_callouts,
            ),
        ] {
            let light = selector == ".theme-light";
            if palette.is_empty()
                && tasks.is_empty()
                && borders.is_empty()
                && self.font_count(light) == 0
            {
                continue;
            }
            let _ = writeln!(css, "{selector} {{");
            for key in FONT_KEYS {
                if let Some(value) = self.font_css(light, key) {
                    let _ = writeln!(css, "  {key}: {value};");
                }
            }
            for key in VARIABLES.into_iter().chain(CODE_COLORS) {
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
                    && let Some(value) = borders.css(key)
                {
                    let _ = writeln!(css, "{selector} {target} {{ {property}: {value}; }}");
                }
            }
            for key in RULES.into_iter().chain(
                palette
                    .keys()
                    .map(String::as_str)
                    .filter(|k| callouts::allowed(k)),
            ) {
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
            && self.light_fonts.is_empty()
            && self.dark_fonts.is_empty()
            && self.light_tasks.is_empty()
            && self.dark_tasks.is_empty()
            && self.light_callouts.is_empty()
            && self.dark_callouts.is_empty()
    }
    pub fn styles_missing_links(&self, light: bool) -> bool {
        let style = self.tasks(light);
        style.filters_missing()
            || style.missing_opacity() != 1.
            || style.missing_wavy().is_some()
            || self.get(light, "--link-unresolved-color").is_some()
            || self
                .get(light, "--link-unresolved-decoration-color")
                .is_some()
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

mod families;
pub mod files;
mod scope;
pub use families::{FONT_KEYS, Face};
pub mod snippets;

fn selectors(list: &[&str]) -> [u8; 2] {
    let mut scores = [0; 2];
    for s in list {
        let rank = scope::palette(s);
        for i in 0..2 {
            scores[i] = scores[i].max(rank[i]);
        }
    }
    scores
}

// Match only complete, known descendants. Unknown ancestors must not turn
// scoped rules (for example a plugin's own editor) into global colors.
fn editor_rules(list: &[&str]) -> Vec<(&'static str, [u8; 2])> {
    let mut scores = [[0u8; 2]; RULES.len()];
    for selector in list {
        let (rank, remaining) = scope::editor_prefix(selector);
        let mut words = remaining.split_ascii_whitespace().peekable();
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
            let value = v.parse_until_before(Delimiter::Bang, raw)?;
            let important = !v.is_exhausted();
            if important && (cssparser::parse_important(v).is_err() || !v.is_exhausted()) {
                raw(v)?;
                return Ok(());
            }
            // Reject overlong icon declarations in both scoped and root rules
            // without multiplying their contents across a list of selectors.
            let value = if key == ICON && value.len() > 4096 {
                "invalid()"
            } else {
                value
            };
            let mut store = |name: &str, ranks: [u8; 2]| {
                for (map, score) in vars.iter_mut().zip(ranks) {
                    let rank = (important, score);
                    if score != 0
                        && map.get(name).is_none_or(|(prev, _)| {
                            (prev.1 & scope::BODY, *prev) <= (score & scope::BODY, rank)
                        })
                    {
                        map.insert(name.to_owned(), (rank, value.to_owned()));
                    }
                }
            };
            if key.starts_with("--") {
                store(&key, scores);
                if value.len() <= 4096
                    && (key == "--callout-color" || CALLOUT_STYLE_KEYS.contains(&key.as_ref()))
                {
                    for (name, ranks) in panels {
                        let target = name.split_once(" / ").unwrap().0;
                        store(&format!("{target} / {key}"), *ranks);
                    }
                }
            } else {
                if key.eq_ignore_ascii_case("color") {
                    store(ROOT_INK, scores);
                }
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
            | "--status-bar-background"
            | "--status-bar-text-color"
            | "--status-bar-border-color"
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
            | "--graph-text"
            | "--graph-line"
            | "--graph-node"
            | "--graph-node-unresolved"
            | "--graph-node-focused"
            | "--graph-node-tag"
            | "--graph-node-attachment"
            | "--search-clear-button-color"
            | "--search-icon-color"
            | "--search-result-background"
            | "--ribbon-background"
            | "--ribbon-background-collapsed"
            | "--vault-profile-color"
            | "--vault-profile-color-hover"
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
            | "--tab-text-color"
            | "--tab-text-color-active"
            | "--tab-text-color-focused"
            | "--tab-text-color-focused-active"
            | "--tab-text-color-focused-active-current"
            | "--tab-text-color-focused-highlighted"
            | "--tab-divider-color"
            | "--tab-outline-color"
            | "--blockquote-border-color"
            | "--blockquote-background-color"
            | "--hr-color"
            | "--link-color-hover"
            | "--link-external-color-hover"
            | "--link-unresolved-color"
            | "--link-unresolved-decoration-color"
            | "--code-comment"
            | "--code-function"
            | "--code-important"
            | "--code-keyword"
            | "--code-operator"
            | "--code-property"
            | "--code-punctuation"
            | "--code-string"
            | "--code-tag"
            | "--code-value"
            | "--code-background"
    )
}

pub fn parse(source: &str) -> Result<Import, &'static str> {
    parse_sources(&[source])
}

pub const MAX_SOURCES: usize = 32;
pub const MAX_BYTES: usize = 512 * 1024;

/// Independent stylesheets share a cascade but never parser state. A malformed
/// final declaration or comment cannot swallow the following snippet.
pub fn parse_sources(sources: &[&str]) -> Result<Import, &'static str> {
    parse_over(sources, None)
}

// Make reviewed values available to var() and currentColor without reporting
// inherited properties as snippet declarations or changing selector priority.
fn inherited<'a>(map: &'a Vars, base: Option<&Colors>, light: bool) -> std::borrow::Cow<'a, Vars> {
    let mut resolved = std::borrow::Cow::Borrowed(map);
    if let Some(base) = base {
        let style = base.tasks(light);
        for key in keys().chain(TASK_KEYS).chain(FONT_KEYS) {
            if key.starts_with("--")
                && !map.contains_key(key)
                && let Some(value) = base
                    .get(light, key)
                    .map(|v| format!("#{v:08x}"))
                    .or_else(|| style.css(key))
                    .or_else(|| base.font_css(light, key))
            {
                resolved
                    .to_mut()
                    .insert(key.to_owned(), ((false, 0), value));
            }
        }
    }
    // Resolve the documented weight scale for var() without counting
    // implicit defaults as user declarations in the imported palette.
    if map.values().any(|(_, v)| v.contains("var(")) {
        for (index, key) in FONT_WEIGHTS[..9].iter().enumerate() {
            if !resolved.contains_key(*key) {
                resolved.to_mut().insert(
                    (*key).to_owned(),
                    ((false, 0), ((index + 1) * 100).to_string()),
                );
            }
        }
    }
    resolved
}

fn parse_over(sources: &[&str], base: Option<&Colors>) -> Result<Import, &'static str> {
    parse_cascade(sources, base, None)
}

fn parse_cascade(
    sources: &[&str],
    base: Option<&Colors>,
    theme: Option<&str>,
) -> Result<Import, &'static str> {
    if !(1..=MAX_SOURCES).contains(&sources.len()) {
        return Err("Choose 1 to 32 CSS sources");
    }
    let mut remaining = MAX_BYTES;
    let mut vars = [Vars::new(), Vars::new()];
    let mut result = Import::default();
    // Independent byte budgets and parser state, shared selector priorities.
    if let Some(css) = theme {
        if css.len() > MAX_BYTES {
            return Err("CSS exceeds 512 KiB");
        }
        scope::collect(css.trim_start_matches('\u{feff}'), &mut vars, &mut result)?;
    }
    for source in sources {
        remaining = remaining
            .checked_sub(source.len())
            .ok_or("CSS exceeds 512 KiB")?;
        scope::collect(
            source.trim_start_matches('\u{feff}'),
            &mut vars,
            &mut result,
        )?;
    }
    let cascade = [
        inherited(&vars[0], base, true),
        inherited(&vars[1], base, false),
    ];
    for (mode, (map, out)) in ["light", "dark"].into_iter().zip(
        vars.iter()
            .zip([&mut result.colors.light, &mut result.colors.dark]),
    ) {
        let extra = map
            .keys()
            .map(String::as_str)
            .filter(|k| callouts::allowed(k))
            .collect::<Vec<_>>();
        if extra.len() > CALLOUT_LIMIT {
            return Err("Too many callout selectors");
        }
        for key in keys().chain(extra) {
            if !map.contains_key(key) {
                continue;
            }
            // An important rule on the element outranks an ordinary typed
            // rule. A root variable is only inherited, regardless of priority.
            if callouts::allowed(key)
                && key != callouts::DEFAULT
                && map
                    .get(callouts::DEFAULT)
                    .is_some_and(|(rank, _)| *rank > map[key].0)
            {
                continue;
            }
            match expressions::resolve(key, &cascade[usize::from(mode == "dark")], mode == "dark") {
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
    for (mode, map, fonts) in [
        ("light", &vars[0], &mut result.colors.light_fonts),
        ("dark", &vars[1], &mut result.colors.dark_fonts),
    ] {
        for (index, key) in FONT_KEYS.into_iter().enumerate() {
            if map.contains_key(key)
                && let Err(reason) =
                    expressions::expanded(key, &cascade[usize::from(mode == "dark")])
                        .and_then(|value| fonts.set(index, &value))
            {
                result.issues.push(Issue {
                    mode,
                    variable: key.to_owned(),
                    reason,
                });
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
                    expressions::expanded(key, &cascade[usize::from(mode == "dark")])
                        .and_then(|v| style.set(key, &v, mode == "dark"))
            {
                result.issues.push(Issue {
                    mode,
                    variable: key.to_owned(),
                    reason,
                });
            }
        }
    }
    result
        .colors
        .light_callouts
        .parse("light", &cascade[0], &mut result.issues);
    result
        .colors
        .dark_callouts
        .parse("dark", &cascade[1], &mut result.issues);
    if result.colors.selector_count() > CALLOUT_LIMIT {
        return Err("Too many callout selectors");
    }
    Ok(result)
}

#[cfg(test)]
mod tab_theme_tests {
    use super::*;

    #[test]
    fn snippet_inherits_theme_variables_without_importing_the_base() {
        let base = parse(
            ".theme-light { --text-normal: #123456; } .theme-dark { --text-normal: #abcdef; }",
        )
        .unwrap()
        .colors;
        let source = "body { --text-muted: var(--text-normal, #777777); }";
        let parsed = parse_over(&[source], Some(&base)).unwrap();
        assert_eq!(parsed.colors.get(true, "--text-muted"), Some(0x123456ff));
        assert_eq!(parsed.colors.get(false, "--text-muted"), Some(0xabcdefff));
        assert_eq!(parsed.colors.get(true, "--text-normal"), None);
        let explicit =
            parse_over(&[source, "body { --text-normal: #444444; }"], Some(&base)).unwrap();
        assert_eq!(explicit.colors.get(true, "--text-muted"), Some(0x444444ff));
        assert_eq!(
            parse(source).unwrap().colors.get(false, "--text-muted"),
            Some(0x777777ff)
        );
    }

    #[test]
    fn header_border_patterns_round_trip_without_changing_bullets() {
        for pattern in [
            "solid", "dashed", "dotted", "double", "inset", "outset", "groove", "ridge",
        ] {
            let import = parse(&format!(
                "body {{ --file-header-border: #123456 {pattern} medium; }}"
            ))
            .unwrap();
            assert!(import.issues.is_empty());
            let style = import.colors.tasks(true);
            assert_eq!(style.file_border_style().unwrap().css(), pattern);
            assert_eq!(
                style.css("--file-header-border").unwrap(),
                format!("3px {pattern} #123456ff")
            );
            let encoded = serde_json::to_string(&style).unwrap();
            assert_eq!(serde_json::from_str::<TaskStyle>(&encoded).unwrap(), style);
            if pattern == "solid" {
                assert!(!encoded.contains("\"style\""));
            }
        }
        let hidden = parse("body { --file-header-border: 2px hidden red; }").unwrap();
        assert_eq!(
            hidden
                .colors
                .tasks(true)
                .css("--file-header-border")
                .as_deref(),
            Some("none")
        );
        for value in [
            "solid dotted",
            "hidden double",
            "dashed 1px 2px",
            "groove red blue",
        ] {
            let import = parse(&format!("body {{ --file-header-border: {value}; }}")).unwrap();
            assert_eq!(import.issues.len(), 2, "{value}");
        }
        let bullets = parse("body { --list-bullet-border: 2px dashed red; }").unwrap();
        assert!(bullets.colors.tasks(true).bullet_border(16., 8.).is_none());
    }

    #[test]
    fn file_border_and_fold_column_follow_the_theme() {
        let import = parse(
            "body { --file-folding-offset: 1.5em; --file-header-border: solid 2px #123456; }
            .theme-dark { --file-folding-offset: 0px; --file-header-border: none; }",
        )
        .unwrap();
        let mut style = import.colors.tasks(true);
        assert_eq!(style.folding_offset(20.), Some(30.));
        assert_eq!(style.file_header_border(), Some((2., Some(0x123456ff))));
        assert_eq!(
            style.css("--file-header-border").as_deref(),
            Some("2px solid #123456ff")
        );
        style.merge(import.colors.tasks(false));
        assert_eq!(style.folding_offset(20.), Some(14.));
        assert_eq!(style.file_header_border(), Some((0., None)));
    }

    #[test]
    fn file_margins_preserve_shorthand_and_theme_overrides() {
        let import = parse(
            "body { --file-margins: 1em 2rem 3px; }
            .theme-dark { --file-margins: 0px 5px 6px 200px; }",
        )
        .unwrap();
        let mut style = import.colors.tasks(true);
        assert_eq!(style.file_margins(18), Some([18., 32., 3., 32.]));
        assert_eq!(style.css("--file-margins").as_deref(), Some("1em 2rem 3px"));
        style.merge(import.colors.tasks(false));
        assert_eq!(style.file_margins(18), Some([0., 5., 6., 128.]));
        assert_eq!(style.count(), 1);
    }

    #[test]
    fn file_styles_follow_the_theme_until_width_is_overridden() {
        let import = parse(
            "
            body { --file-line-width: 45em; --file-header-font-size: 125%;
                --file-header-font-weight: 550; --file-header-justify: flex-start; }
            .theme-dark { --file-line-width: 54rem; --file-header-justify: space-between; }
        ",
        )
        .unwrap();
        let style = import.colors.tasks(true);
        assert_eq!(style.file_header(), (Some(17.5), Some(550.), "flex-start"));
        assert_eq!(style.file_width(16), Some(720));
        assert_eq!(style.file_width(20), Some(900));
        let width = |value: &str| {
            parse(&format!("body {{ --file-line-width: {value}; }}"))
                .unwrap()
                .colors
                .tasks(true)
        };
        assert_eq!(
            width("70vw").file_width_at(16, Some(1200.), None),
            Some(840)
        );
        let in_window =
            |spec: &str, x, y| width(spec).file_width_in_window(16, Some(x), Some(y), None);
        assert_eq!(in_window("80vh", 1400., 800.), Some(640));
        assert_eq!(in_window("80vmin", 800., 1400.), Some(640));
        assert_eq!(in_window("50vmax", 1400., 800.), Some(700));
        assert_eq!(in_window("50vmax", 1400., 0.), None);
        assert_eq!(
            in_window("clamp(35em, 60vw, 900px)", 1400., 800.),
            Some(840)
        );
        assert_eq!(in_window("min(50rem, 80vh)", 1500., 800.), Some(640));
        assert_eq!(in_window("calc(75vw - 2em)", 1200., 800.), Some(868));
        let combined = width("min(80ch, calc(100% - 2rem))");
        assert_eq!(
            combined.file_width_in_pane(16, 1600., 800., Some(10.), 750.),
            Some(718)
        );
        assert_eq!(
            combined.file_width_in_pane(16, 1600., 800., Some(10.), 1200.),
            Some(800)
        );
        assert_eq!(combined, width("min(80ch, 100% - 2rem)"));
        assert_eq!(combined, width(&combined.css("--file-line-width").unwrap()));
        let mixed = width("calc(90% - 2em)");
        assert!(mixed.file_width_needs_pane());
        assert_eq!(
            mixed.file_width_in_pane(16, 1600., 800., None, 1000.),
            Some(868)
        );
        assert_eq!(
            mixed.file_width_in_pane(16, 1600., 800., None, 800.),
            Some(688)
        );
        assert_eq!(
            width("min(75%, 60vw)").file_width_in_pane(16, 1600., 800., None, 800.),
            Some(600)
        );
        assert_eq!(
            width("clamp(50ch, 80%, 900px)").file_width_in_pane(16, 1600., 800., Some(10.), 1200.),
            Some(900)
        );
        let adaptive = width("max(68ch, 50vw)");
        assert!(adaptive.file_width_uses_zero());
        assert_eq!(
            adaptive.file_width_at(16, Some(1000.), Some(10.)),
            Some(680)
        );
        assert_eq!(
            adaptive.css("--file-line-width").as_deref(),
            Some("max(68ch, 50vw)")
        );
        assert_eq!(width("75%").file_width_fraction(), Some(0.75));
        assert_eq!(width("80ch").file_width_at(16, None, Some(9.5)), Some(760));
        assert_eq!(width("80ch").file_width(16), None);
        assert_eq!(
            width("80ch").css("--file-line-width").as_deref(),
            Some("80ch")
        );
        let mut a = crate::Appearance {
            theme_colors: import.colors,
            font: 16,
            light: true,
            ..Default::default()
        };
        let mut p = crate::Workspace::default();
        assert_eq!(p.effective_line_width(&a), 720);
        a.light = false;
        assert_eq!(p.effective_line_width(&a), 864);
        assert_eq!(a.theme_colors.tasks(false).file_header().2, "space-between");
        p.line_width = Some(760);
        assert_eq!(p.effective_line_width(&a), 760);
        p.line_width = None;
        assert_eq!(p.effective_line_width(&a), 864);
        let mut merged = TaskStyle::default();
        merged.merge(style);
        assert_eq!(merged.css("--file-line-width").as_deref(), Some("45em"));
        assert_eq!(merged.count(), 4);
    }

    #[test]
    fn desktop_selector_lists_respect_specificity_and_unknown_negations() {
        let import = parse(
            "
            body { --text-normal: #123456; }
            :where(.theme-dark, .theme-light) { --text-normal: #777777; }
            .is-desktop:is(.theme-dark, .is-mobile) { --text-normal: #112233; }
            body:not(.theme-dark, .is-mobile) { --text-normal: #abcdef; }
            body:not(.plugin-flag) { --text-normal: #000000 !important; }
        ",
        )
        .unwrap();
        assert_eq!(import.colors.light["--text-normal"], 0xabcdefff);
        assert_eq!(import.colors.dark["--text-normal"], 0x112233ff);
        assert_eq!(scope::root(":where(.theme-dark)"), [0, 1]);
        assert_eq!(scope::root(":is(.theme-dark, .unknown)"), [0, 0]);
        assert_eq!(scope::root(":not(.is-mobile) .plugin"), [0, 0]);
    }

    #[test]
    fn current_color_uses_the_cascaded_foreground_of_each_component() {
        let import = parse_sources(&[
            "
            body {
                color: #112233;
                --text-normal: currentColor;
                --tag-background: rgb(from currentColor b g r / 50%);
                --table-header-background: currentColor;
                --table-header-color: currentColor;
                --table-text-color: #243648;
                --blockquote-border-color: color-mix(in srgb, currentColor 50%, transparent);
            }
            @supports (color: currentColor) {
                .cm-activeLineGutter { background-color: currentColor; }
            }
            .cm-lineNumbers { color: #405060; }",
            ".theme-dark { --tag-color: #123456; --table-header-color: #abcdef; }
             .theme-light { --tag-color: #fedcba; }",
        ])
        .unwrap();
        assert!(import.issues.is_empty());
        assert_eq!(import.colors.light["--tag-background"], 0xbadcfe80);
        assert_eq!(import.colors.dark["--tag-background"], 0x56341280);
        assert_eq!(import.colors.light["--table-header-background"], 0x243648ff);
        assert_eq!(import.colors.dark["--table-header-background"], 0xabcdefff);
        assert_eq!(import.colors.light["--blockquote-border-color"], 0x11223380);
        assert_eq!(import.colors.dark[ACTIVE_GUTTER], 0x405060ff);
        assert!(!import.colors.light.contains_key(ROOT_INK));
        assert_eq!(
            parse(&import.colors.to_css()).unwrap().colors,
            import.colors
        );
    }

    #[test]
    fn current_color_never_invents_a_foreground_or_follows_a_cycle() {
        let import =
            parse("body { --text-normal: currentColor; --tag-background: CURRENTCOLOR; }").unwrap();
        assert_eq!(import.issues.len(), 4);
        assert!(
            import
                .issues
                .iter()
                .all(|i| i.reason == "missingCurrentColor")
        );
        let import =
            parse("body { --tag-color: var(--tag-color); --tag-background: currentColor; }")
                .unwrap();
        assert!(import.issues.iter().any(|i| i.reason == "variableCycle"));
        assert!(!import.colors.dark.contains_key("--tag-background"));
    }

    #[test]
    fn computed_color_channels_preserve_inner_delimiters_and_units() {
        let import = parse(
            "
            body {
                --accent-h: 90deg;
                --accent-s: 80%;
                --accent-l: 40%;
                --text-accent: hsl(calc(var(--accent-h) + 30deg)
                    min(100%, var(--accent-s) + 20%) calc(var(--accent-l) + 10%));
                --text-selection: rgb(calc(510 / 2) clamp(0, 64, 128) 0 / calc(100% / 2));
                --text-muted: rgba(max(0, 30), calc(60 / 2), min(30, 40), 1);
                --text-normal: color-mix(in srgb, rgb(255 0 0) calc(100% / 4), blue);
            }
            @supports (color: hsl(calc(.5turn - 100grad) 100% 50%)) {
                .theme-dark { --accent-h: .5turn; --text-accent: hsl(calc(var(--accent-h) + 60deg), 100%, 50%); }
            }",
        ).unwrap();
        assert!(import.issues.is_empty());
        assert_eq!(import.colors.light["--text-accent"], 0x00ff00ff);
        assert_eq!(import.colors.dark["--text-accent"], 0x0000ffff);
        assert_eq!(import.colors.light["--text-selection"], 0xff400080);
        assert_eq!(import.colors.light["--text-muted"], 0x1e1e1eff);
        assert_eq!(import.colors.dark["--text-normal"], 0x4000bfff);
        assert_eq!(
            parse(&import.colors.to_css()).unwrap().colors,
            import.colors
        );
        for value in [
            "hsl(calc(1turn + 10) 100% 50%)",
            "hsl(calc(80%) 100% 50%)",
            "rgb(calc(1px + 2px) 20 30)",
            "rgb(0 0 0 / calc(1 / 0))",
            "rgb(1 2 3 / min(1deg, 2deg))",
            "color-mix(in srgb, red calc(1 / 2), blue)",
        ] {
            assert!(expressions::literal(value, false).is_none(), "{value}");
        }
    }

    #[test]
    fn paragraph_spacing_roundtrips_with_dark_override() {
        let import =
            parse("body { --p-spacing: calc(1em - .25em); } .theme-dark { --p-spacing: 0px; }")
                .unwrap();
        assert!(import.issues.is_empty());
        let colors = import.colors;
        assert_eq!(
            colors
                .tasks(true)
                .paragraph_spacing
                .unwrap()
                .pixels(20., 16., 0.),
            15.
        );
        assert_eq!(
            colors
                .tasks(false)
                .paragraph_spacing
                .unwrap()
                .pixels(20., 16., 0.),
            0.
        );
        assert_eq!(parse(&colors.to_css()).unwrap().colors, colors);
        assert!(
            parse("body { --p-spacing: -2px; }")
                .unwrap()
                .colors
                .is_empty()
        );
    }

    #[test]
    fn heading_spacing_is_independent_of_list_spacing() {
        let import = parse(
            "body { --heading-spacing: calc(.5em + .25em); --list-spacing: 3px; }
             .theme-dark { --heading-spacing: 0px; }",
        )
        .unwrap();
        assert!(import.issues.is_empty());
        let colors = import.colors;
        let light = colors.tasks(true);
        assert_eq!(light.heading_spacing.unwrap().pixels(20., 16., 0.), 15.);
        assert_eq!(light.spacing.unwrap().pixels(20., 16., 0.), 3.);
        assert_eq!(
            colors
                .tasks(false)
                .heading_spacing
                .unwrap()
                .pixels(20., 16., 0.),
            0.
        );
        assert_eq!(parse(&colors.to_css()).unwrap().colors, colors);
        assert!(
            parse("body { --heading-spacing: -1em; }")
                .unwrap()
                .colors
                .is_empty()
        );
    }

    #[test]
    fn css_math_preserves_units_precedence_and_shorthands() {
        let import = parse(
            "
            body {
                --step: 4px;
                --nav-item-padding: calc(var(--step) / 2) max(6px, var(--step) * 2);
                --h1-size: clamp(1em, calc((1em + .25em) * 2), 2em);
                --h1-weight: calc(400 + 100 * 2);
                --line-height-normal: calc(3 / 2);
                --callout-border-width: calc(1px + 2px) min(3px, 1px);
                --callout-border-opacity: calc(100% / 2);
            }
        ",
        )
        .unwrap();
        assert!(import.issues.is_empty());
        assert_eq!(
            import.colors.light_callouts.resolve("note", 14.),
            ([3., 1., 3., 1.], 0.5)
        );
        let styles = import.colors.tasks(true);
        for (key, expected) in [
            ("--nav-item-padding", "2px 8px"),
            ("--h1-size", "2em"),
            ("--h1-weight", "600"),
            ("--line-height-normal", "1.5"),
        ] {
            assert_eq!(styles.css(key).as_deref(), Some(expected));
        }
        for value in [
            "calc(1px + 1em)",
            "calc(1turn + 90deg)",
            "min(2rem, 3%)",
            "calc(1em / 0)",
            "calc(1px * 1px)",
            "calc(2px + )",
            "clamp(1px, 2px)",
        ] {
            let import = parse(&format!("body {{ --h1-size: {value}; }}")).unwrap();
            assert_eq!(import.issues.len(), 2, "{value}");
            assert!(import.colors.tasks(true).css("--h1-size").is_none());
        }
    }

    #[test]
    fn font_weight_scale_and_additive_strong_use_the_surrounding_weight() {
        let css = "body { --font-weight: var(--font-medium); --bold-modifier: calc(120 + 80);
            --h2-weight: var(--font-extrabold); }
            .theme-dark { --bold-weight: 720; }";
        let result = parse(css).unwrap();
        assert!(result.issues.is_empty());
        let light = result.colors.tasks(true);
        assert_eq!(light.body_weight(), 500.);
        assert_eq!(light.strong_weight(light.body_weight()), 700.);
        assert_eq!(light.strong_weight(light.heading_weight(2).unwrap()), 1000.);
        assert_eq!(light.strong_weight(900.), 1000.);
        assert_eq!(result.colors.tasks(false).strong_weight(800.), 720.);
        assert_eq!(
            parse(&result.colors.to_css()).unwrap().colors,
            result.colors
        );
    }

    #[test]
    fn body_beats_inherited_document_values_and_unknown_ancestors_stay_scoped() {
        let css = r#"
          html > body.theme-dark { --text-normal: #123456; }
          body.theme-dark { --text-normal: #eeeeee; }
          body { --text-normal: #ffffff; }
          :root { --text-normal: #000000 !important; }
          :root .theme-light { --text-muted: #444444; }
          html > body.theme-light .callout[data-callout="tip"] { --callout-color: 17,34,51; }
          html .plugin body { --text-normal: #999999 !important; }
          html > .cm-activeLine { background-color: #111111; }
        "#;
        let result = parse(css).unwrap().colors;
        assert_eq!(result.get(true, "--text-normal"), Some(0xffffffff));
        assert_eq!(result.get(false, "--text-normal"), Some(0x123456ff));
        assert_eq!(result.get(true, "--text-muted"), Some(0x444444ff));
        assert_eq!(result.get(false, "--text-muted"), None);
        assert!(result.callout_samples(true).any(|(id, _)| id == "tip"));
        assert!(!result.callout_samples(false).any(|(id, _)| id == "tip"));
        assert_eq!(scope::palette("html > .cm-activeLine"), [0, 0]);
        assert_eq!(
            scope::editor_prefix("html>body.theme-dark .cm-activeLine"),
            ([0, 7], " .cm-activeLine")
        );
    }

    #[test]
    fn nested_theme_classes_use_max_specificity_and_reject_unknown_branches() {
        assert_eq!(
            scope::root(":is(.is-mobile.theme-dark, .theme-light)"),
            [5, 0]
        );
        assert_eq!(
            scope::root("body:where(.is-desktop:not(.theme-dark))"),
            [2, 0]
        );
        assert_eq!(
            scope::root(".is-desktop:not(:is(.is-mobile,.theme-light))"),
            [0, 5]
        );
        for bad in [
            ":not(:is(.unknown, .theme-dark))",
            ":not(.theme-dark .is-desktop)",
            ":where(.theme-dark,)",
            ":is(.theme-dark))",
            ":not(:where())",
        ] {
            assert_eq!(scope::root(bad), [0, 0]);
        }
    }

    #[test]
    fn missing_link_filters_round_trip_in_order_and_clear_with_none() {
        let base=parse("body { --dim: 50%; --link-unresolved-filter: invert() brightness(var(--dim)) opacity(calc(1 / 2)); --link-unresolved-opacity: 50%; }").unwrap().colors;
        let overlay = parse(".theme-dark { --link-unresolved-filter: brightness(0.5) invert(); }")
            .unwrap()
            .colors;
        let colors = base.overlay(overlay);
        let red = [1., 0., 0., 1.];
        assert_eq!(colors.tasks(true).missing_rgba(red), [0., 0.5, 0.5, 0.25]);
        assert_eq!(colors.tasks(false).missing_rgba(red), [0.5, 1., 1., 0.5]);
        assert_eq!(parse(&colors.to_css()).unwrap().colors, colors);
        let profile = serde_json::to_string(&colors).unwrap();
        assert_eq!(serde_json::from_str::<Colors>(&profile).unwrap(), colors);
        let clear = parse("body { --link-unresolved-filter: none; }")
            .unwrap()
            .colors;
        assert_eq!(
            colors.overlay(clear).tasks(false).missing_rgba(red),
            [1., 0., 0., 0.5]
        );
        let hue = parse("body { --link-unresolved-filter: hue-rotate(-0.75turn); }")
            .unwrap()
            .colors;
        assert!(hue.styles_missing_links(true));
        let [r, g, b, a] = hue.tasks(true).missing_rgba(red);
        assert!(r.abs() < 0.00001 && (g - 0.356).abs() < 0.00001 && b == 0. && a == 1.);
        for bad in [
            "brightness(2) blur(4px)",
            "invert(-10%)",
            "hue-rotate(2px)",
            "brightness(2) url(#shape)",
        ] {
            let rule = format!("body {{ --link-unresolved-filter: {bad}; }}");
            let result = parse(&rule).unwrap();
            assert!(!result.colors.styles_missing_links(true));
            assert!(!result.issues.is_empty());
        }
    }

    #[test]
    fn missing_link_metrics_and_opacity_follow_the_theme() {
        let base = parse("body { --link-weight: 525; --link-decoration-thickness: 10%; }")
            .unwrap()
            .colors;
        let overlay=parse(".theme-dark { --link-unresolved-opacity: 35%; --link-unresolved-decoration-color: #22884480; --link-unresolved-decoration-style: wavy; --link-weight: bold; }").unwrap().colors;
        let colors = base.overlay(overlay);
        assert!(colors.styles_missing_links(false));
        assert!(!colors.styles_missing_links(true));
        assert_eq!(colors.tasks(true).link_weight(), Some(525.));
        let dark = colors.tasks(false);
        assert_eq!(dark.link_weight(), Some(700.));
        assert_eq!(dark.missing_wavy(), Some(true));
        for name in ["dotted", "dashed", "double"] {
            let rule = format!("body {{ --link-unresolved-decoration-style: {name}; }}");
            let patterned = parse(&rule).unwrap().colors;
            assert_eq!(patterned.tasks(true).missing_pattern().unwrap().css(), name);
            assert_eq!(parse(&patterned.to_css()).unwrap().colors, patterned);
            let reset = parse("body { --link-unresolved-decoration-style: solid; }")
                .unwrap()
                .colors;
            assert_eq!(patterned.overlay(reset).tasks(true).missing_pattern(), None);
        }
        assert_eq!(dark.missing_opacity(), 0.35);
        assert_eq!(dark.link_width(20.), 2.);
        assert_eq!(
            colors.get(false, "--link-unresolved-decoration-color"),
            Some(0x22884480)
        );
        assert_eq!(parse(&colors.to_css()).unwrap().colors, colors);
        let invalid=parse("body { --link-decoration-thickness:-1px; --link-unresolved-opacity:130%; --link-unresolved-decoration-style: blink; }").unwrap();
        assert!(!invalid.issues.is_empty());
        assert!(!invalid.colors.styles_missing_links(true));
        assert_eq!(invalid.colors.tasks(true).link_width(16.), 1.);
    }

    #[test]
    fn link_shorthand_preserves_patterns_width_and_hover_reset() {
        let colors = parse("body { --link-decoration: dotted underline 2px #12345678; --link-decoration-hover: underline wavy 10% currentColor; --link-external-decoration: underline double 0.2em rgb(1 2 3); }").unwrap().colors;
        let style = colors.tasks(true);
        assert_eq!(style.link_line_color(false, false), Some(0x12345678));
        assert_eq!(style.link_line_color(false, true), None);
        assert_eq!(style.link_line_color(true, true), Some(0x010203ff));
        assert_eq!(style.link_width_for(false, false, 16.), 2.);
        assert_eq!(style.link_width_for(false, true, 20.), 2.);
        assert_eq!(style.link_width_for(true, true, 20.), 4.);
        assert_eq!(
            style.link_line(false, false, false).1.unwrap().css(),
            "dotted"
        );
        assert_eq!(style.link_line(false, true, false), (true, None));
        assert_eq!(
            style.link_line(true, true, false).1.unwrap().css(),
            "double"
        );
        assert_eq!(parse(&colors.to_css()).unwrap().colors, colors);
        let reset = parse("body { --link-decoration: underline; }")
            .unwrap()
            .colors;
        let next = colors.overlay(reset).tasks(true);
        assert_eq!(next.link_line(false, false, false), (false, None));
        assert_eq!(next.link_line_color(false, false), None);
        assert_eq!(next.link_width_for(false, false, 16.), 1.);
    }

    #[test]
    fn link_decorations_override_hover_independently_and_round_trip() {
        let base = parse("body { --link-decoration: underline; --link-external-decoration: none; --link-color-hover: #123456; }").unwrap().colors;
        let overlay = parse(".theme-dark { --link-decoration-hover: none; --link-external-decoration-hover: underline; --link-unresolved-color: #abcdef80; }").unwrap().colors;
        let colors = base.overlay(overlay);
        let dark = colors.tasks(false);
        assert_eq!(dark.link_underline(false, false), Some(true));
        assert_eq!(dark.link_underline(false, true), Some(false));
        assert_eq!(dark.link_underline(true, false), Some(false));
        assert_eq!(dark.link_underline(true, true), Some(true));
        assert_eq!(colors.tasks(true).link_underline(false, true), Some(true));
        assert_eq!(colors.tasks(true).link_underline(true, true), Some(false));
        assert_eq!(
            colors.get(false, "--link-unresolved-color"),
            Some(0xabcdef80)
        );
        assert_eq!(parse(&colors.to_css()).unwrap().colors, colors);
        let invalid = parse("body { --link-decoration: blink; }").unwrap();
        assert!(
            invalid
                .colors
                .tasks(true)
                .link_underline(false, false)
                .is_none()
        );
        assert!(!invalid.issues.is_empty());
    }

    #[test]
    fn code_colors_cascade_and_round_trip_in_both_modes() {
        let declarations = CODE_COLORS
            .iter()
            .map(|name| format!("{name}: var(--ink);"))
            .collect::<String>();
        let source = format!(
            "body {{ --ink: #12345680; {declarations} }} .theme-dark {{ --ink: #abcdef; }}"
        );
        let colors = parse_sources(&[&source, ".theme-light { --code-string: #445566; }"])
            .unwrap()
            .colors;
        for key in CODE_COLORS {
            let light = if key == "--code-string" {
                0x445566ff
            } else {
                0x12345680
            };
            assert_eq!(colors.get(true, key), Some(light));
            assert_eq!(colors.get(false, key), Some(0xabcdefff));
        }
        assert_eq!(parse(&colors.to_css()).unwrap().colors, colors);
    }

    #[test]
    fn color_scheme_conditions_and_nested_colors_follow_the_imported_profile() {
        let import = parse(
            "
            body {
                --shade: light-dark(#123456, #abcdef);
                --text-normal: color-mix(in srgb, var(--shade) 100%, black);
                --list-bullet-border: 1px solid var(--shade);
                --tab-stacked-shadow: 0 1px light-dark(rgb(1,2,3), rgb(4,5,6));
            }
            @media screen and ((prefers-color-scheme: dark) or (prefers-color-scheme: light)) {
                body { --text-muted: #102030; }
            }
            @media not ((prefers-color-scheme: light) and (prefers-color-scheme: light)) {
                body { --text-muted: #405060; }
            }
            @media not ((prefers-color-scheme: dark) and (unknown: x)) {
                body { --text-muted: red !important; }
            }
        ",
        )
        .unwrap();
        assert!(import.issues.is_empty());
        assert_eq!(import.colors.light["--text-normal"], 0x123456ff);
        assert_eq!(import.colors.dark["--text-normal"], 0xabcdefff);
        assert_eq!(import.colors.light["--text-muted"], 0x102030ff);
        assert_eq!(import.colors.dark["--text-muted"], 0x405060ff);
        assert_eq!(
            parse(&import.colors.to_css()).unwrap().colors,
            import.colors
        );
        let invalid = parse("body { --text-normal: light-dark(red, broken()); }").unwrap();
        assert_eq!(invalid.issues.len(), 2);
    }

    #[test]
    fn color_supports_conditions_gate_both_profiles_and_nested_media() {
        let import = parse(
            "
            body { --text-normal: red; --text-muted: #123456; }
            @SUPPORTS (color: color-mix(in srgb, red, blue)) and
                ((background-color: light-dark(red, blue)) or (color: unsupported())) {
                body { --text-normal: light-dark(#001122, #334455); }
                @media screen and (prefers-color-scheme: dark) {
                    body { --text-muted: #abcdef; }
                }
            }
            @media (prefers-color-scheme: light) {
                @supports not (color: unsupported()) {
                    body { --text-muted: #abcdef; }
                }
            }
            @supports not (display: grid) { body { --text-normal: red !important; } }
            @supports not (color: var(--missing)) { body { --text-muted: red !important; } }
            @supports (color: #fff) or (display: grid) { body { --text-muted: red !important; } }
            @supports (color: red) and (color: green) or (color: blue) {
                body { --text-normal: red !important; }
            }
            @supports (border-color: #fff) { .theme-light { --text-faint: #102030; } }
            @supports not (border-color: red blue) { body { --text-muted: red !important; } }
            ",
        )
        .unwrap();
        assert!(import.issues.is_empty());
        assert_eq!(import.colors.light["--text-normal"], 0x001122ff);
        assert_eq!(import.colors.dark["--text-normal"], 0x334455ff);
        assert_eq!(import.colors.light["--text-muted"], 0xabcdefff);
        assert_eq!(import.colors.dark["--text-muted"], 0xabcdefff);
        assert_eq!(import.colors.light["--text-faint"], 0x102030ff);
        assert!(!import.colors.dark.contains_key("--text-faint"));
    }

    #[test]
    fn stacked_shadows_roundtrip_and_reject_invalid_layers_atomically() {
        let key = "--tab-stacked-shadow";
        let colors = parse(".theme-light { --shade: rgba(0, 0, 0, 0.5); --tab-stacked-shadow: -2px 0 4px var(--shade), inset currentColor 0 1px 0 -1px; }").unwrap();
        assert!(colors.issues.is_empty());
        let again = parse(&colors.colors.to_css()).unwrap();
        let mut style = again.colors.tasks(true);
        let layers = style
            .stack_metrics()
            .shadows(0xff7700ff)
            .collect::<Vec<_>>();
        assert_eq!(
            layers,
            [
                (false, 0x00000080, [-2., 0., 4., 0.]),
                (true, 0xff7700ff, [0., 1., 0., -1.])
            ]
        );
        let reset = parse(".theme-light { --tab-stacked-shadow: none; }").unwrap();
        style.merge(reset.colors.tasks(true));
        assert_eq!(style.css(key).as_deref(), Some("none"));
        for invalid in [
            "1px",
            "0 0 -1px",
            "0 0, inset",
            "0 0, 0 0, 0 0, 0 0",
            "0 0 url(x)",
        ] {
            let import = parse(&format!(".theme-light {{ {key}: {invalid}; }}")).unwrap();
            assert!(import.colors.tasks(true).css(key).is_none());
        }
    }

    #[test]
    fn stacked_pane_width_tracks_each_group_and_preserves_a_header() {
        let css =
            ".theme-light { --tab-stacked-pane-width: 60%; --tab-stacked-header-width: 40px; }
                   .theme-dark { --tab-stacked-pane-width: 20em; --tab-stacked-font-size: 15px; }";
        let import = parse(css).unwrap();
        assert!(import.issues.is_empty());
        let restored = parse(&import.colors.to_css()).unwrap().colors;
        let light = restored.tasks(true).stack_metrics();
        let wide = light.stack_widths(800., 20);
        assert_eq!((wide.reserved, wide.editor, wide.capacity), (480., 480., 8));
        let small = light.stack_widths(420., 20);
        assert!((small.reserved - 252.).abs() < 0.001);
        assert_eq!((small.editor, small.capacity), (260., 4));
        assert_eq!(light.stack_widths(420., 1).editor, 380.);
        let dark = restored.tasks(false).stack_metrics();
        assert_eq!(dark.stack_widths(800., 20).reserved, 300.);
        let tiny = dark.stack_widths(90., 20);
        assert_eq!((tiny.editor, tiny.capacity), (58., 1));
        assert_eq!(dark.stack_widths(90., 0).capacity, 0);
        let invalid = parse(".theme-light { --tab-stacked-pane-width: 0; }").unwrap();
        assert!(
            invalid
                .issues
                .iter()
                .any(|issue| issue.variable == "--tab-stacked-pane-width")
        );
    }

    #[test]
    fn stacked_writing_modes_roundtrip_and_merge_independently() {
        let key = "--tab-stacked-text-writing-mode";
        for mode in [
            "vertical-rl",
            "vertical-lr",
            "sideways-rl",
            "sideways-lr",
            "horizontal-tb",
        ] {
            let input = format!(
                ".theme-light {{ {key}: {mode}; }} .theme-dark {{ --tab-stacked-text-align: end; }}"
            );
            let first = parse(&input).unwrap();
            assert!(first.issues.is_empty());
            let second = parse(&first.colors.to_css()).unwrap();
            let mut merged = second.colors.tasks(true);
            merged.merge(second.colors.tasks(false));
            assert_eq!(merged.stack_metrics().writing_mode, mode);
            assert_eq!(merged.stack_metrics().text_align, "end");
            assert_eq!(merged.count(), 2);
        }
        let invalid = parse(".theme-dark { --tab-stacked-text-writing-mode: diagonal; }").unwrap();
        assert!(
            invalid
                .issues
                .iter()
                .any(|i| i.reason == "unsupportedStackWritingMode")
        );
        assert_eq!(
            invalid.colors.tasks(false).stack_metrics().writing_mode,
            "vertical-rl"
        );
    }

    #[test]
    fn tab_curve_and_highlight_survive_merge_and_export() {
        let import = parse(".theme-light { --tab-font-size: 16px; --tab-curve: .5em; --tab-radius: 3px; --tab-text-color-focused-highlighted: #11223380; } .theme-dark { --tab-curve: 0; --tab-text-color: #ffffff99; }").unwrap();
        assert!(import.issues.is_empty());
        let restored = parse(&import.colors.to_css()).unwrap();
        assert!(restored.issues.is_empty());
        let colors = restored.colors;
        let light = colors.tasks(true).tab_metrics();
        assert_eq!(light.curve, 8.);
        assert_eq!(light.active_radius, Some(3.));
        assert_eq!(
            colors.get(true, "--tab-text-color-focused-highlighted"),
            Some(0x11223380)
        );
        assert_eq!(colors.get(false, "--tab-text-color"), Some(0xffffff99));
        let mut style = colors.tasks(true);
        style.merge(colors.tasks(false));
        assert_eq!(style.tab_metrics().curve, 0.);
        assert_eq!(style.tab_metrics().active_radius, Some(3.));
    }

    #[test]
    fn tab_curve_is_bounded_and_independent_of_tab_width() {
        let normal = TaskStyle::default().tab_metrics();
        let capped = parse(".theme-dark { --tab-curve: 100%; }")
            .unwrap()
            .colors
            .tasks(false)
            .tab_metrics();
        assert_eq!(normal.curve, 6.);
        assert_eq!(capped.curve, 18.);
        assert_eq!(normal.width, capped.width);
        let invalid = parse(".theme-light { --tab-curve: -1px; }").unwrap();
        assert!(
            invalid
                .issues
                .iter()
                .any(|issue| issue.variable == "--tab-curve")
        );
        assert_eq!(invalid.colors.tasks(true).tab_metrics().curve, normal.curve);
    }
}
