use super::*;
use tasks::Length;

pub const WIDTH: &str = "--callout-border-width";
pub const OPACITY: &str = "--callout-border-opacity";
pub const ICON: &str = "--callout-icon";
pub const CALLOUT_STYLE_KEYS: [&str; 3] = [WIDTH, OPACITY, ICON];

fn icon(name: &str) -> Option<LucideIcon> {
    let name = name.strip_prefix("lucide-").unwrap_or(name);
    LucideIcon::from_name(match name {
        "alert-circle" => "circle-alert",
        "alert-triangle" => "triangle-alert",
        "alert-octagon" => "octagon-alert",
        "check-circle" => "circle-check",
        "check-circle-2" => "circle-check-big",
        "check-square" => "square-check-big",
        "help-circle" => "circle-question-mark",
        "x-circle" => "circle-x",
        "edit-3" => "pen-line",
        "more-horizontal" => "ellipsis",
        "more-vertical" => "ellipsis-vertical",
        "file-edit" => "file-pen",
        _ => name,
    })
}

pub fn default_icon(kind: &str) -> LucideIcon {
    match kind {
        "abstract" => LucideIcon::ClipboardList,
        "info" => LucideIcon::Info,
        "todo" => LucideIcon::CircleCheck,
        "tip" => LucideIcon::Flame,
        "success" => LucideIcon::Check,
        "question" => LucideIcon::CircleQuestionMark,
        "warning" => LucideIcon::TriangleAlert,
        "failure" => LucideIcon::X,
        "danger" => LucideIcon::Zap,
        "bug" => LucideIcon::Bug,
        "example" => LucideIcon::List,
        "quote" => LucideIcon::Quote,
        _ => LucideIcon::Pencil,
    }
}

pub fn callout_style_key(key: &str) -> bool {
    match key.split_once(" / ") {
        Some((selector, property)) => {
            CALLOUT_STYLE_KEYS.contains(&property)
                && callouts::allowed(&format!("{selector} / --callout-color"))
        }
        None => CALLOUT_STYLE_KEYS.contains(&key),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Value {
    Width(Vec<Length>),
    Opacity(u16),
    Icon(String),
    Svg(InlineSvg),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CalloutStyles(BTreeMap<String, Value>);

impl CalloutStyles {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn count(&self) -> usize {
        self.0.len()
    }
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.0
            .keys()
            .map(String::as_str)
            .filter(|k| callout_style_key(k))
    }
    pub fn merge(&mut self, other: Self) {
        self.0.extend(other.0);
    }
    pub fn css(&self, key: &str) -> Option<String> {
        match self.0.get(key)? {
            Value::Width(lengths) if (1..=4).contains(&lengths.len()) => Some(
                lengths
                    .iter()
                    .map(|l| l.css())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            Value::Svg(svg) => Some(svg.css()),
            Value::Icon(name) => icon(name).map(|i| format!("lucide-{}", i.name())),
            Value::Opacity(v) => Some((f64::from((*v).min(1000)) / 1000.).to_string()),
            _ => None,
        }
    }
    fn value(&self, id: &str, prop: &str) -> Option<&Value> {
        if self.is_empty() {
            return None;
        }
        if callouts::valid(id)
            && let Some(v) = self
                .0
                .get(&format!(".callout[data-callout=\"{id}\"] / {prop}"))
        {
            return Some(v);
        }
        self.0
            .get(&format!(".callout / {prop}"))
            .or_else(|| self.0.get(prop))
    }
    fn asset(value: &Value) -> Option<CalloutIcon> {
        match value {
            Value::Svg(svg) => Some(CalloutIcon::Svg(svg.clone())),
            Value::Icon(name) => icon(name).map(CalloutIcon::Lucide),
            _ => None,
        }
    }
    pub fn icon_rule(&self, key: &str) -> Option<CalloutIcon> {
        Self::asset(self.0.get(key)?)
    }
    pub fn icon(&self, id: &str, kind: &str) -> CalloutIcon {
        self.value(id, ICON)
            .and_then(Self::asset)
            .unwrap_or_else(|| CalloutIcon::Lucide(default_icon(kind)))
    }
    pub fn resolve(&self, id: &str, em: f32) -> ([f32; 4], f32) {
        let opacity = match self.value(id, OPACITY) {
            Some(Value::Opacity(n)) => f32::from((*n).min(1000)) / 1000.,
            _ => 1.,
        };
        let default = [0., 0., 0., 2.];
        let Some(Value::Width(values)) = self.value(id, WIDTH) else {
            return (default, opacity);
        };
        let edges = match values.as_slice() {
            [a] => [a, a, a, a],
            [a, b] => [a, b, a, b],
            [a, b, c] => [a, b, c, b],
            [a, b, c, d] => [a, b, c, d],
            _ => return (default, opacity),
        };
        (edges.map(|v| v.pixels(em, 16., 0.).clamp(0., 32.)), opacity)
    }
    fn set(&mut self, key: &str, text: &str) -> Result<(), &'static str> {
        let value = if key.ends_with(ICON) {
            let mut parser = Parser::new(text);
            let parsed = match parser.next() {
                Ok(cssparser::Token::QuotedString(s)) if s.trim_start().starts_with("<svg") => {
                    Value::Svg(InlineSvg::try_from(s.trim().to_owned())?)
                }
                Ok(cssparser::Token::Ident(name) | cssparser::Token::QuotedString(name)) => {
                    Value::Icon(icon(name).ok_or("unsupportedIcon")?.name().to_owned())
                }
                _ => return Err("unsupportedIcon"),
            };
            parser.expect_exhausted().map_err(|_| "unsupportedIcon")?;
            parsed
        } else if key.ends_with(WIDTH) {
            let lengths = text
                .split_ascii_whitespace()
                .take(5)
                .map(|s| Length::parse(WIDTH, s))
                .collect::<Option<Vec<_>>>()
                .ok_or("unsupportedLength")?;
            if !(1..=4).contains(&lengths.len()) {
                return Err("unsupportedLength");
            }
            Value::Width(lengths)
        } else {
            let mut parser = Parser::new(text);
            let v = match parser.next() {
                Ok(cssparser::Token::Number { value, .. }) => *value,
                Ok(cssparser::Token::Percentage { unit_value, .. }) => *unit_value,
                _ => return Err("unsupportedOpacity"),
            };
            if !(0.0..=1.0).contains(&v) || parser.expect_exhausted().is_err() {
                return Err("unsupportedOpacity");
            }
            Value::Opacity((v * 1000.).round() as u16)
        };
        self.0.insert(key.to_owned(), value);
        Ok(())
    }
    pub(super) fn parse(&mut self, mode: &'static str, map: &Vars, issues: &mut Vec<Issue>) {
        for key in map.keys().filter(|k| callout_style_key(k)) {
            if let Some((selector, prop)) = key.split_once(" / ")
                && selector != ".callout"
                && map
                    .get(&format!(".callout / {prop}"))
                    .is_some_and(|(rank, _)| *rank > map[key].0)
            {
                continue;
            }
            if let Err(reason) =
                expressions::expanded(key, map).and_then(|v| self.set(key, v.trim()))
            {
                issues.push(Issue {
                    mode,
                    variable: key.clone(),
                    reason,
                });
            }
        }
    }
}

impl Colors {
    pub fn callout_styles(&self, light: bool) -> &CalloutStyles {
        if light {
            &self.light_callouts
        } else {
            &self.dark_callouts
        }
    }
    pub fn callout_style_keys<'a>(
        &'a self,
        other: &'a Self,
    ) -> std::collections::BTreeSet<&'a str> {
        [self, other]
            .into_iter()
            .flat_map(|c| c.light_callouts.keys().chain(c.dark_callouts.keys()))
            .collect()
    }
    pub fn selector_count(&self) -> usize {
        self.callout_keys()
            .into_iter()
            .chain(self.callout_style_keys(self))
            .filter_map(|s| s.split_once(" / ").map(|(target, _)| target))
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    }
}
