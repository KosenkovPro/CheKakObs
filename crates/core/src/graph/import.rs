//! Shared graph settings decoder for explicit imports and global graph bookmarks.
use super::Group;
use crate::{GraphState, shortcut_import::UniqueEntries};
use serde::Deserialize;
use serde_json::{Value, json};

pub const PARAMETER_LIMITS: [(f32, f32); 7] = [
    (0.4, 3.),
    (0.3, 4.),
    (0., 3.),
    (0., 2.),
    (0., 50.),
    (0., 3.),
    (25., 700.),
];

impl GraphState {
    pub fn initial(anchor: Option<String>, follow_note: bool) -> Self {
        Self {
            panel_open: Some(false),
            tab_pinned: false,
            active: true,
            follow_note,
            follow_editor: None,
            options: super::Options {
                local: anchor,
                ..Default::default()
            },
            colors: String::new(),
            groups: vec![],
            sections: [true, false, false, false],
            zoom: 1.,
            pan: [0.; 2],
            arrows: false,
            highlight: Default::default(),
            radius: 1.,
            thickness: 1.,
            fade: 0.,
        }
    }
}

#[derive(Deserialize)]
struct Colors {
    #[serde(rename = "colorGroups")]
    groups: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    query: String,
    color: Color,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Color {
    rgb: u32,
    #[serde(default = "opaque")]
    a: f64,
}

fn opaque() -> f64 {
    1.
}

fn query(text: &str) -> bool {
    text.len() <= 4096
        && !text.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

pub struct GraphImport {
    pub next: GraphState,
    pub changes: Vec<Value>,
    pub ignored: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Settings,
    Bookmark,
    Workspace,
}

impl GraphImport {
    pub fn parse(before: &GraphState, text: &str) -> Result<Self, &'static str> {
        Self::decode(before, text, Source::Settings)
    }

    pub(crate) fn bookmark(text: &str) -> Result<Self, &'static str> {
        Self::decode(&GraphState::initial(None, false), text, Source::Bookmark)
    }

    pub(crate) fn workspace(anchor: Option<String>, text: &str) -> Result<Self, &'static str> {
        Self::decode(&GraphState::initial(anchor, false), text, Source::Workspace)
    }

    fn decode(before: &GraphState, text: &str, source: Source) -> Result<Self, &'static str> {
        if text.len() > 65536 {
            return Err("graph.json exceeds 64 KiB");
        }
        let text = text.trim_start_matches('\u{feff}');
        let UniqueEntries(mut input) = serde_json::from_str::<UniqueEntries<Value>>(text)
            .map_err(|_| "Expected graph.json with at most 512 unique fields")?;
        let supplied = input.len();
        let mut next = before.clone();
        let mut changes = vec![];
        let o = &mut next.options;
        for (key, target) in [
            ("showTags", &mut o.tags),
            ("showAttachments", &mut o.attachments),
            ("hideUnresolved", &mut o.existing_only),
            ("showOrphans", &mut o.orphans),
            ("showArrow", &mut next.arrows),
        ] {
            if let Some(value) = input.remove(key) {
                let v = value.as_bool().ok_or("Expected a boolean graph switch")?;
                if *target != v {
                    changes.push(json!({"field":key,"before":*target,"after":v}));
                    *target = v;
                }
            }
        }
        for (i, (key, target)) in [
            ("nodeSizeMultiplier", &mut next.radius),
            ("lineSizeMultiplier", &mut next.thickness),
            ("textFadeMultiplier", &mut next.fade),
            ("centerStrength", &mut o.center),
            ("repelStrength", &mut o.repel),
            ("linkStrength", &mut o.strength),
            ("linkDistance", &mut o.distance),
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(value) = input.remove(key) {
                let v = value.as_f64().ok_or("Expected a numeric graph parameter")?;
                let (min, max) = PARAMETER_LIMITS[i];
                if !(min..=max).contains(&(v as f32)) {
                    return Err("Graph parameter outside the supported slider range");
                }
                let v = v as f32;
                if *target != v {
                    changes.push(json!({"field":key,"before":*target,"after":v}));
                    *target = v;
                }
            }
        }
        if let Some(v) = input.remove("search") {
            let text = v
                .as_str()
                .filter(|s| query(s))
                .ok_or("Invalid graph search")?;
            if text != o.query {
                changes.push(json!({"field":"search","before":o.query,"after":text}));
                o.query = text.to_owned();
            }
        }
        if input.remove("colorGroups").is_some() {
            // Typed decoding also rejects duplicate or unknown nested rule fields.
            let colors: Colors = serde_json::from_str(text).map_err(|_| "Invalid colorGroups")?;
            if colors.groups.len() > Group::LIMIT {
                return Err("Too many graph groups");
            }
            let mut groups = Vec::new();
            for rule in colors.groups {
                if rule.color.rgb > 0xffffff || rule.color.a != 1. || !query(&rule.query) {
                    return Err("Expected graph queries and opaque RGB colors");
                }
                groups.push(Group {
                    query: rule.query,
                    color: rule.color.rgb,
                });
            }
            if groups != next.groups {
                changes.push(json!({"field":"colorGroups","before":next.groups,"after":groups}));
                next.groups = groups;
            }
        }
        super::FilterPlan::compile(&o.query, &next.groups)
            .map_err(|_| "Unsupported graph search or group filter")?;

        if source == Source::Workspace {
            if let Some(local) = &o.local {
                if let Some(file) = input.remove("file")
                    && file.as_str() != Some(local.as_str())
                {
                    return Err("Inconsistent local graph path");
                }
                if let Some(value) = input.remove("localJumps") {
                    o.depth = value
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or("Invalid graph depth")?;
                }
                for (key, target) in [
                    ("localBacklinks", &mut o.incoming),
                    ("localForelinks", &mut o.outgoing),
                    ("localInterlinks", &mut o.neighbor_links),
                ] {
                    if let Some(value) = input.remove(key) {
                        *target = value.as_bool().ok_or("Invalid local graph switch")?;
                    }
                }
            }
            if let Some(value) = input.remove("close") {
                next.panel_open = Some(!value.as_bool().ok_or("Invalid graph panel")?);
            }
        }
        if source != Source::Settings {
            for (section, key) in next.sections.iter_mut().zip([
                "collapse-filter",
                "collapse-color-groups",
                "collapse-display",
                "collapse-forces",
            ]) {
                if let Some(value) = input.remove(key) {
                    *section = !value.as_bool().ok_or("Invalid graph section")?;
                }
            }
            if let Some(value) = input.remove("scale") {
                next.zoom = value.as_f64().ok_or("Invalid graph scale")? as f32;
            }
            if (source == Source::Bookmark && supplied == input.len()) || !next.valid() {
                return Err("Missing or invalid global graph settings");
            }
        }
        Ok(Self {
            next,
            changes,
            ignored: input.len(),
        })
    }
}
