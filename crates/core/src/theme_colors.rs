//! Decode a limited subset of user-supplied CSS. No file, network or script access.
use cssparser::{Delimiter, ParseError, Parser};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const VARIABLES: [&str; 101] = [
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
    BULLET_BORDER, BULLET_TRANSFORM, DECORATION, HEADING_SIZES, HEADING_STYLES, HEADING_WEIGHTS,
    InlineTitle, LINE_HEIGHT, NUMBERED, STACK_KEYS, StackMetrics, StackWidths, TAB_KEYS, TASK_KEYS,
    TITLE_HEIGHT, TITLE_KEYS, TITLE_STYLE, TITLE_WEIGHT, TabMetrics, TaskStyle,
};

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
            && self.light_tasks.is_empty()
            && self.dark_tasks.is_empty()
            && self.light_callouts.is_empty()
            && self.dark_callouts.is_empty()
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

pub mod files;
mod scope;
pub mod snippets;

fn selectors(list: &[&str]) -> [u8; 2] {
    let mut scores = [0; 2];
    for s in list {
        let rank = scope::root(s);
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
        let (first, rest) = scope::first_compound(selector);
        let mode = scope::root(first);
        let (rank, remaining) = if mode == [0, 0] {
            ([1u8, 1], *selector)
        } else {
            (mode.map(scope::descendant_rank), rest)
        };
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
                    if score != 0 && map.get(name).is_none_or(|(prev, _)| *prev <= rank) {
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
            | "--hr-color"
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
    if !(1..=MAX_SOURCES).contains(&sources.len()) {
        return Err("Choose 1 to 32 CSS sources");
    }
    let mut remaining = MAX_BYTES;
    let mut vars = [Vars::new(), Vars::new()];
    let mut result = Import::default();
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
            match expressions::resolve(key, map, mode == "dark") {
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
                    expressions::expanded(key, map).and_then(|v| style.set(key, &v, mode == "dark"))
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
        .parse("light", &vars[0], &mut result.issues);
    result
        .colors
        .dark_callouts
        .parse("dark", &vars[1], &mut result.issues);
    if result.colors.selector_count() > CALLOUT_LIMIT {
        return Err("Too many callout selectors");
    }
    Ok(result)
}

#[cfg(test)]
mod tab_theme_tests {
    use super::*;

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
