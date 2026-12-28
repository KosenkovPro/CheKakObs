//! Import a closed set of static SVG shapes. Rebuild the document instead
//! of forwarding the CSS string to a renderer, even for persisted profiles.
use super::LucideIcon;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::sync::Arc;

const NS: &str = "http://www.w3.org/2000/svg";
const INVALID: &str = "unsupportedSvg";
const LIMIT: usize = 4094; // Leave room for quotes in a CSS declaration.

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct InlineSvg {
    xml: Arc<str>,
    label: Arc<str>,
}

impl From<InlineSvg> for String {
    fn from(svg: InlineSvg) -> String {
        svg.xml.to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CalloutIcon {
    Lucide(LucideIcon),
    Svg(InlineSvg),
}
impl CalloutIcon {
    pub fn name(&self) -> &str {
        match self {
            Self::Lucide(i) => i.name(),
            Self::Svg(s) => &s.label,
        }
    }
    pub fn svg(&self) -> String {
        match self {
            Self::Lucide(i) => i.svg(),
            Self::Svg(s) => s.xml.to_string(),
        }
    }
}

fn finite(s: &str) -> bool {
    s.parse::<f64>()
        .is_ok_and(|v| v.is_finite() && v.abs() <= 1_000_000.)
}

fn attribute(name: &str, value: &str) -> bool {
    if value.is_empty()
        || !value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" .,-+()%#".contains(&c))
    {
        return false;
    }
    match name {
        "d" => {
            use svgtypes::SimplePathSegment::*;
            let bounded = |p: &[f64]| p.iter().all(|n| n.is_finite() && n.abs() <= 1_000_000.);
            let mut draws = false;
            for part in svgtypes::SimplifyingPathParser::from(value) {
                let Ok(part) = part else { return false };
                let valid = match part {
                    MoveTo { x, y } => bounded(&[x, y]),
                    LineTo { x, y } => {
                        draws = true;
                        bounded(&[x, y])
                    }
                    CurveTo {
                        x1,
                        y1,
                        x2,
                        y2,
                        x,
                        y,
                    } => {
                        draws = true;
                        bounded(&[x1, y1, x2, y2, x, y])
                    }
                    Quadratic { x1, y1, x, y } => {
                        draws = true;
                        bounded(&[x1, y1, x, y])
                    }
                    ClosePath => true,
                };
                if !valid {
                    return false;
                }
            }
            draws && value.starts_with(['M', 'm'])
        }
        "points" => {
            let mut n = 0;
            for x in svgtypes::NumberListParser::from(value) {
                if !x.is_ok_and(|v| v.is_finite() && v.abs() <= 1_000_000.) {
                    return false;
                }
                n += 1;
            }
            n >= 4 && n % 2 == 0
        }
        "fill" | "stroke" => {
            matches!(value, "none" | "currentColor") || value.parse::<svgtypes::Color>().is_ok()
        }
        "stroke-linecap" => matches!(value, "butt" | "square" | "round"),
        "stroke-linejoin" => matches!(value, "miter" | "round" | "bevel"),
        "fill-rule" | "clip-rule" => matches!(value, "evenodd" | "nonzero"),
        "opacity" | "stroke-opacity" | "fill-opacity" => {
            value.parse::<f64>().is_ok_and(|v| (0.0..=1.0).contains(&v))
        }
        "transform" => value.parse::<svgtypes::Transform>().is_ok_and(|t| {
            [t.a, t.b, t.c, t.d, t.e, t.f]
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 10000.)
        }),
        "x" | "y" | "x1" | "y1" | "x2" | "y2" | "cx" | "cy" | "r" | "rx" | "ry" | "width"
        | "height" | "stroke-width" | "stroke-miterlimit" | "stroke-dashoffset" => finite(value),
        _ => false,
    }
}

fn shape(
    node: roxmltree::Node<'_, '_>,
    depth: usize,
    out: &mut String,
    shapes: &mut usize,
) -> Result<(), &'static str> {
    if depth > 8 || out.len() > LIMIT {
        return Err(INVALID);
    }
    let tag = node.tag_name().name();
    if node.tag_name().namespace().is_some_and(|ns| ns != NS) {
        return Err(INVALID);
    }
    if depth == 0 {
        if tag != "svg" {
            return Err(INVALID);
        }
        let vb = if let Some(view) = node.attribute("viewBox") {
            view.parse::<svgtypes::ViewBox>().map_err(|_| INVALID)?
        } else {
            let dim = |name: &str| {
                node.attribute(name)
                    .and_then(|v| v.trim_end_matches("px").parse::<f64>().ok())
                    .unwrap_or(24.)
            };
            svgtypes::ViewBox::new(0., 0., dim("width"), dim("height"))
        };
        if ![vb.x, vb.y, vb.w, vb.h]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 1_000_000.)
            || vb.w < 0.01
            || vb.h < 0.01
        {
            return Err(INVALID);
        }
        write!(
            out,
            r#"<svg xmlns="{NS}" width="24" height="24" viewBox="{} {} {} {}""#,
            vb.x, vb.y, vb.w, vb.h
        )
        .unwrap();
    } else {
        match tag {
            "g" => (),
            "path" | "line" | "circle" | "ellipse" | "rect" | "polygon" | "polyline" => {
                *shapes += 1
            }
            _ => return Err(INVALID),
        }
        let positive = |attr: &str| {
            node.attribute(attr)
                .and_then(|v| v.trim().parse::<f64>().ok())
                .is_some_and(|v| v > 0.)
        };
        let valid = match tag {
            "path" => node.has_attribute("d"),
            "polygon" | "polyline" => node.has_attribute("points"),
            "rect" => positive("width") && positive("height"),
            "ellipse" => positive("rx") && positive("ry"),
            "circle" => positive("r"),
            "line" => ["x1", "x2", "y1", "y2"]
                .iter()
                .any(|a| node.has_attribute(*a)),
            _ => true,
        };
        if !valid {
            return Err(INVALID);
        }
        write!(out, "<{tag}").unwrap();
    }
    for a in node.attributes() {
        if a.namespace().is_some() {
            return Err(INVALID);
        }
        let name = a.name();
        if (depth == 0 && matches!(name, "viewBox" | "width" | "height" | "version"))
            || matches!(
                name,
                "id" | "class" | "role" | "aria-label" | "aria-hidden" | "focusable"
            )
        {
            continue;
        }
        let value = a.value().trim();
        if !attribute(name, value) {
            return Err(INVALID);
        }
        write!(out, " {name}=\"{value}\"").unwrap();
    }
    if !matches!(tag, "g" | "svg") {
        if node
            .children()
            .any(|c| !c.is_text() || !c.text().unwrap_or("").trim().is_empty())
        {
            return Err(INVALID);
        }
        out.push_str("/>");
        return Ok(());
    }
    out.push('>');
    for c in node.children() {
        if c.is_element() {
            shape(c, depth + 1, out, shapes)?
        } else if !c.is_comment() && !(c.is_text() && c.text().unwrap_or("").trim().is_empty()) {
            return Err(INVALID);
        }
    }
    write!(out, "</{tag}>").unwrap();
    Ok(())
}

impl TryFrom<String> for InlineSvg {
    type Error = &'static str;
    fn try_from(xml: String) -> Result<Self, Self::Error> {
        if xml.len() > LIMIT || xml.contains("<!") || xml.contains("<?") {
            return Err(INVALID);
        }
        let doc = roxmltree::Document::parse_with_options(
            &xml,
            roxmltree::ParsingOptions {
                allow_dtd: false,
                nodes_limit: 128,
                ..Default::default()
            },
        )
        .map_err(|_| INVALID)?;
        let mut out = String::new();
        let mut shapes = 0;
        shape(doc.root_element(), 0, &mut out, &mut shapes)?;
        if shapes == 0 || out.len() > LIMIT {
            return Err(INVALID);
        }
        let label = format!("svg-{}", blake3::hash(out.as_bytes()).to_hex());
        Ok(Self {
            xml: out.into(),
            label: label.into(),
        })
    }
}
impl InlineSvg {
    pub(super) fn css(&self) -> String {
        format!("'{}'", self.xml)
    }
}
