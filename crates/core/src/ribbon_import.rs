//! Parse only the ribbon from user-supplied JSON. Never open workspace files.
use serde::{
    Deserialize, Deserializer,
    de::{Error, MapAccess, Visitor},
};
use std::collections::BTreeSet;

#[derive(Default, Debug)]
pub struct RibbonImport {
    pub buttons: Vec<(&'static str, bool)>,
    pub ignored: usize,
}

#[derive(Deserialize)]
struct Source {
    #[serde(rename = "left-ribbon", default)]
    ribbon: Option<Ribbon>,
    #[serde(rename = "hiddenItems", default)]
    items: Option<RibbonImport>,
}

#[derive(Deserialize)]
struct Ribbon {
    #[serde(rename = "hiddenItems")]
    items: RibbonImport,
}

impl RibbonImport {
    pub fn parse(source: &str) -> Option<Self> {
        if source.len() > 65536 {
            return None;
        }
        let doc: Source =
            serde_json::from_str(source.strip_prefix('\u{feff}').unwrap_or(source)).ok()?;
        let result = match (doc.ribbon, doc.items) {
            (Some(ribbon), None) => ribbon.items,
            (None, Some(items)) => items,
            _ => return None,
        };
        (!result.buttons.is_empty()).then_some(result)
    }

    /// Keep buttons absent from the source in their exact slots.
    pub fn reorder(&self, before: &[String]) -> Vec<String> {
        let mut ids = self
            .buttons
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| before.iter().any(|key| key == id));
        before
            .iter()
            .map(|key| {
                if self.buttons.iter().any(|(id, _)| key == id) {
                    ids.next().unwrap_or(key).to_owned()
                } else {
                    key.clone()
                }
            })
            .collect()
    }
}

impl<'de> Deserialize<'de> for RibbonImport {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        struct Buttons;
        impl<'de> Visitor<'de> for Buttons {
            type Value = RibbonImport;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("ordered ribbon visibility map")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RibbonImport, A::Error> {
                let mut out = RibbonImport::default();
                let mut seen = BTreeSet::new();
                while let Some((key, value)) = map.next_entry::<String, serde_json::Value>()? {
                    if seen.len() >= 512
                        || key.len() > 512
                        || key.chars().any(char::is_control)
                        || !seen.insert(key.clone())
                    {
                        return Err(A::Error::custom("invalid or duplicate ribbon key"));
                    }
                    // Match single-button built-ins by stable module prefix, independent of locale.
                    let module = key
                        .split_once(':')
                        .filter(|(_, s)| !s.trim().is_empty())
                        .map(|p| p.0);
                    let id = match module {
                        Some("switcher") => "quick",
                        Some("graph") => "graph",
                        Some("canvas") => "new-canvas",
                        Some("daily-notes") => "today",
                        Some("templates") => "templates",
                        Some("command-palette") => "palette",
                        Some("bases") => "new-base",
                        Some("random-note") => "random-note",
                        Some("zk-prefixer") => "unique-note",
                        Some("workspaces") => "layouts",
                        Some("audio-recorder") => "record-start",
                        _ => {
                            out.ignored += 1;
                            continue;
                        }
                    };
                    if out.buttons.iter().any(|(other, _)| *other == id) {
                        return Err(A::Error::custom("ambiguous ribbon command"));
                    }
                    out.buttons.push((
                        id,
                        value
                            .as_bool()
                            .ok_or_else(|| A::Error::custom("expected boolean"))?,
                    ));
                }
                Ok(out)
            }
        }
        de.deserialize_map(Buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn localized_ribbon_preserves_json_order_and_unmentioned_slots() {
        let data = r#"{"left-ribbon":{"hiddenItems":{"graph:Граф":true,"other:X":false,"switcher:Поиск":false}}}"#;
        let parsed = RibbonImport::parse(data).unwrap();
        assert_eq!(parsed.ignored, 1);
        assert_eq!(parsed.buttons, [("graph", true), ("quick", false)]);
        assert_eq!(
            parsed.reorder(&["quick".into(), "new".into(), "graph".into()]),
            ["graph", "new", "quick"]
        );
    }
    #[test]
    fn ambiguous_and_invalid_visibility_are_rejected() {
        for data in [
            r#"{"hiddenItems":{"graph:a":true,"graph:a":false}}"#,
            r#"{"hiddenItems":{"graph:a":true,"graph:b":true}}"#,
            r#"{"hiddenItems":{"graph:a":"false"}}"#,
            r#"{"hiddenItems":{"unknown:a":true}}"#,
        ] {
            assert!(RibbonImport::parse(data).is_none());
        }
    }
}
