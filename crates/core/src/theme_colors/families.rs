//! Inert CSS font-family lists. Never request a font resource.
use super::{Colors, Parser};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

pub const FONT_KEYS: [&str; 9] = [
    "--font-interface-theme",
    "--font-text-theme",
    "--font-monospace-theme",
    "--h1-font",
    "--h2-font",
    "--h3-font",
    "--h4-font",
    "--h5-font",
    "--h6-font",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Face {
    Named(String),
    Generic(String),
}

impl Face {
    pub fn name(&self) -> &str {
        match self {
            Self::Named(s) | Self::Generic(s) => s,
        }
    }
}

fn generic(name: &str) -> bool {
    matches!(
        name,
        "system-ui"
            | "sans-serif"
            | "serif"
            | "monospace"
            | "ui-monospace"
            | "ui-sans-serif"
            | "ui-serif"
            | "ui-rounded"
            | "cursive"
            | "fantasy"
            | "emoji"
            | "math"
            | "fangsong"
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Vec<Face>>")]
pub(super) struct Families([Vec<Face>; FONT_KEYS.len()]);

impl TryFrom<Vec<Vec<Face>>> for Families {
    type Error = &'static str;
    fn try_from(mut lists: Vec<Vec<Face>>) -> Result<Self, Self::Error> {
        // Profiles written before per-heading stacks contain only UI, body and code.
        if lists.len() == 3 {
            lists.resize_with(FONT_KEYS.len(), Vec::new);
        }
        let lists = lists.try_into().map_err(|_| "unsupportedFontFamily")?;
        Self::validated(lists)
    }
}

impl Families {
    fn validated(lists: [Vec<Face>; FONT_KEYS.len()]) -> Result<Self, &'static str> {
        for list in &lists {
            if list.len() > 32
                || list
                    .iter()
                    .any(|face| matches!(face, Face::Generic(s) if !generic(s)))
                || !crate::Appearance::valid_font_order(
                    &list.iter().map(|f| f.name().to_owned()).collect::<Vec<_>>(),
                )
            {
                return Err("unsupportedFontFamily");
            }
        }
        Ok(Self(lists))
    }
}

impl Families {
    pub(super) fn is_empty(&self) -> bool {
        self.0.iter().all(Vec::is_empty)
    }
    pub(super) fn merge(&mut self, other: Self) {
        for (stack, next) in self.0.iter_mut().zip(other.0) {
            if !next.is_empty() {
                *stack = next;
            }
        }
    }

    pub(super) fn set(&mut self, index: usize, value: &str) -> Result<(), &'static str> {
        let list = Parser::new(value)
            .parse_comma_separated(|p| {
                if let Ok(name) = p.try_parse(|p| p.expect_string_cloned()) {
                    p.expect_exhausted()?;
                    return Ok(Face::Named(name.to_string()));
                }
                let mut name = p.expect_ident()?.to_string();
                while !p.is_exhausted() {
                    name.push(' ');
                    name.push_str(p.expect_ident()?);
                }
                let lower = name.to_ascii_lowercase();
                if matches!(
                    lower.as_str(),
                    "initial" | "unset" | "inherit" | "revert" | "revert-layer" | "default"
                ) {
                    return Err(p.new_error_for_next_token::<()>());
                }
                Ok(if generic(&lower) {
                    Face::Generic(lower)
                } else {
                    Face::Named(name)
                })
            })
            .map_err(|_| "unsupportedFontFamily")?;
        let mut next = Self::default();
        next.0[index] = list;
        self.merge(Self::validated(next.0)?);
        Ok(())
    }
}

impl Colors {
    pub fn font_stack(&self, light: bool, key: &str) -> &[Face] {
        let Some(index) = FONT_KEYS.iter().position(|v| *v == key) else {
            return &[];
        };
        let families = if light {
            &self.light_fonts
        } else {
            &self.dark_fonts
        };
        &families.0[index]
    }

    pub fn heading_font_stack(&self, light: bool, level: usize) -> &[Face] {
        match level {
            1..=6 => self.font_stack(light, FONT_KEYS[level + 2]),
            _ => &[],
        }
    }

    pub fn font_css(&self, light: bool, key: &str) -> Option<String> {
        let stack = self.font_stack(light, key);
        if stack.is_empty() {
            return None;
        }
        let mut out = String::new();
        for face in stack {
            if !out.is_empty() {
                out.push_str(", ");
            }
            match face {
                Face::Generic(s) => out.push_str(s),
                Face::Named(s) => {
                    out.push('"');
                    for ch in s.chars() {
                        if ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_') {
                            out.push(ch);
                        } else {
                            let _ = write!(out, "\\{:x} ", u32::from(ch));
                        }
                    }
                    out.push('"');
                }
            }
        }
        Some(out)
    }
    pub fn font_count(&self, light: bool) -> usize {
        FONT_KEYS
            .iter()
            .filter(|key| !self.font_stack(light, key).is_empty())
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme_colors::parse;

    #[test]
    fn font_lists_keep_quoted_names_and_generic_fallbacks() {
        let theme = parse(
            r#"body {
            --local: "A, B", Noto Sans;
            --font-text-theme: var(--local), serif;
            --font-interface-theme: system-ui;
            --font-monospace-theme: "monospace", monospace;
        }
        .theme-dark { --font-text-theme: "Night"; }"#,
        )
        .unwrap();
        assert!(theme.issues.is_empty());
        let colors = theme.colors;
        assert_eq!(colors.font_count(true), 3);
        assert_eq!(
            colors.font_stack(true, FONT_KEYS[1]),
            &[
                Face::Named("A, B".into()),
                Face::Named("Noto Sans".into()),
                Face::Generic("serif".into())
            ]
        );
        assert_eq!(
            colors.font_stack(false, FONT_KEYS[1]),
            &[Face::Named("Night".into())]
        );
        assert_eq!(parse(&colors.to_css()).unwrap().colors, colors);
        let saved = serde_json::to_vec(&colors).unwrap();
        assert_eq!(serde_json::from_slice::<Colors>(&saved).unwrap(), colors);
    }

    #[test]
    fn heading_families_follow_scheme_and_keep_legacy_profiles() {
        let legacy: Families = serde_json::from_str(r#"[[],[{"Named":"Legacy"}],[]]"#).unwrap();
        assert_eq!(legacy.0[1], [Face::Named("Legacy".into())]);
        assert!(legacy.0[3..].iter().all(Vec::is_empty));
        assert!(serde_json::from_str::<Families>("[[],[],[],[]]").is_err());
        let css = r#"body { --h1-font: "A, B", serif; --h6-font: var(--h1-font); }
                     .theme-dark { --h6-font: monospace; }"#;
        let theme = parse(css).unwrap();
        assert!(theme.issues.is_empty());
        let c = theme.colors;
        assert_eq!(c.heading_font_stack(true, 6), c.heading_font_stack(true, 1));
        assert_eq!(c.heading_font_stack(true, 6).len(), 2);
        assert_eq!(
            c.heading_font_stack(false, 6),
            &[Face::Generic("monospace".into())]
        );
        assert!(c.heading_font_stack(true, 2).is_empty());
        assert_eq!(parse(&c.to_css()).unwrap().colors, c);
        assert_eq!(
            serde_json::from_slice::<Colors>(&serde_json::to_vec(&c).unwrap()).unwrap(),
            c
        );
    }

    #[test]
    fn font_list_rejects_resources_and_overlong_lists() {
        for value in [
            "url(local.woff)".to_owned(),
            "local(Example)".into(),
            vec!["Name"; 33].join(","),
        ] {
            let import = parse(&format!("body {{ --font-text-theme: {value}; }}")).unwrap();
            assert!(import.colors.is_empty());
            assert!(
                import
                    .issues
                    .iter()
                    .any(|issue| issue.reason == "unsupportedFontFamily")
            );
        }
        let colors = parse(r#"body { --font-text-theme: "</style>;", serif; }"#)
            .unwrap()
            .colors;
        assert!(!colors.to_css().contains("</style>"));
        assert_eq!(parse(&colors.to_css()).unwrap().colors, colors);
    }
}
