use super::*;
use cssparser::Token;

mod bullet;
use bullet::{Border, Transform};
pub const BULLET_BORDER: &str = "--list-bullet-border";
pub const BULLET_TRANSFORM: &str = "--list-bullet-transform";

pub const SIZE: &str = "--checkbox-size";
pub const RADIUS: &str = "--checkbox-radius";
pub const MARGIN: &str = "--checkbox-margin-inline-start";
pub const DECORATION: &str = "--checklist-done-decoration";
pub const NUMBERED: &str = "--list-numbered-style";
const INDENT: &str = "--list-indent";
const EDITING: &str = "--list-indent-editing";
const SOURCE: &str = "--list-indent-source";
const SPACING: &str = "--list-spacing";
const BULLET_SIZE: &str = "--list-bullet-size";
const BULLET_RADIUS: &str = "--list-bullet-radius";
const BULLET_PAD: &str = "--list-bullet-end-padding";
const NAV_SIZE: &str = "--nav-item-size";
const NAV_GUIDE: &str = "--nav-indentation-guide-width";
const NAV_PADDING: &str = "--nav-item-children-padding-start";
const NAV_MARGIN: &str = "--nav-item-children-margin-start";
const ITEM_PADDING: &str = "--nav-item-padding";
const PARENT_PADDING: &str = "--nav-item-parent-padding";
const ITEM_WEIGHT: &str = "--nav-item-weight";
const ACTIVE_WEIGHT: &str = "--nav-item-weight-active";
const HOVER_WEIGHT: &str = "--nav-item-weight-hover";
const HEADING: &str = "--nav-heading-weight";
const HEADING_HOVER: &str = "--nav-heading-weight-hover";
pub const TASK_KEYS: [&str; 25] = [
    HEADING,
    HEADING_HOVER,
    ITEM_PADDING,
    PARENT_PADDING,
    ITEM_WEIGHT,
    ACTIVE_WEIGHT,
    HOVER_WEIGHT,
    NAV_SIZE,
    NAV_GUIDE,
    NAV_PADDING,
    NAV_MARGIN,
    BULLET_BORDER,
    BULLET_TRANSFORM,
    SIZE,
    RADIUS,
    MARGIN,
    DECORATION,
    INDENT,
    EDITING,
    SOURCE,
    SPACING,
    NUMBERED,
    BULLET_SIZE,
    BULLET_RADIUS,
    BULLET_PAD,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Numbering {
    Decimal,
    DecimalLeadingZero,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
    None,
}
impl Numbering {
    fn css(self) -> &'static str {
        match self {
            Self::Decimal => "decimal",
            Self::DecimalLeadingZero => "decimal-leading-zero",
            Self::LowerAlpha => "lower-alpha",
            Self::UpperAlpha => "upper-alpha",
            Self::LowerRoman => "lower-roman",
            Self::UpperRoman => "upper-roman",
            Self::None => "none",
        }
    }

    pub fn label(self, mut n: u64) -> String {
        match self {
            Self::None => String::new(),
            Self::DecimalLeadingZero => format!("{n:02}."),
            Self::LowerAlpha | Self::UpperAlpha if n > 0 => {
                let mut digits = Vec::new();
                let first = if self == Self::LowerAlpha { b'a' } else { b'A' };
                while n > 0 {
                    n -= 1;
                    digits.push(char::from(first + (n % 26) as u8));
                    n /= 26;
                }
                digits.into_iter().rev().chain(['.']).collect()
            }
            Self::LowerRoman | Self::UpperRoman if (1..=3999).contains(&n) => {
                let mut text = String::new();
                for (value, digit) in [
                    (1000, "M"),
                    (900, "CM"),
                    (500, "D"),
                    (400, "CD"),
                    (100, "C"),
                    (90, "XC"),
                    (50, "L"),
                    (40, "XL"),
                    (10, "X"),
                    (9, "IX"),
                    (5, "V"),
                    (4, "IV"),
                    (1, "I"),
                ] {
                    while n >= value {
                        text.push_str(digit);
                        n -= value;
                    }
                }
                if self == Self::LowerRoman {
                    text.make_ascii_lowercase();
                }
                text.push('.');
                text
            }
            _ => format!("{n}."),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Unit {
    Px,
    Em,
    Rem,
    Percent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Length {
    thousandths: i32,
    unit: Unit,
}

impl Length {
    pub(super) fn parse(key: &str, text: &str) -> Option<Self> {
        let mut p = Parser::new(text);
        let length = Self::next(key, &mut p)?;
        p.expect_exhausted().ok()?;
        Some(length)
    }

    fn next(key: &str, p: &mut Parser<'_>) -> Option<Self> {
        let (amount, unit) = match p.next().ok()? {
            Token::Dimension { value, unit, .. } => (
                *value,
                match unit.to_ascii_lowercase().as_str() {
                    "px" => Unit::Px,
                    "em" => Unit::Em,
                    "rem" => Unit::Rem,
                    _ => return None,
                },
            ),
            Token::Number { value, .. } if *value == 0. => (0., Unit::Px),
            Token::Percentage { unit_value, .. }
                if matches!(key, RADIUS | BULLET_RADIUS | BULLET_TRANSFORM) =>
            {
                (*unit_value * 100., Unit::Percent)
            }
            _ => return None,
        };
        if !amount.is_finite()
            || amount.abs() > 10000.
            || (!matches!(key, MARGIN | BULLET_TRANSFORM) && amount < 0.)
        {
            return None;
        }
        let thousandths = (amount * 1000.).round() as i32;
        if matches!(key, SIZE | NAV_SIZE) && thousandths == 0 {
            return None;
        }
        Some(Self { thousandths, unit })
    }

    pub fn pixels(self, em: f32, rem: f32, side: f32) -> f32 {
        let factor = match self.unit {
            Unit::Px => 1.,
            Unit::Em => em,
            Unit::Rem => rem,
            Unit::Percent => side / 100.,
        };
        self.thousandths as f32 * factor / 1000.
    }

    pub(super) fn css(self) -> String {
        let suffix = match self.unit {
            Unit::Px => "px",
            Unit::Em => "em",
            Unit::Rem => "rem",
            Unit::Percent => "%",
        };
        format!("{}{suffix}", f64::from(self.thousandths) / 1000.)
    }
}

// Normalize the CSS shorthand to top, right, bottom, left. Parsing consumes
// the whole declaration before mutating a palette, including after var() expansion.
fn item_padding(key: &str, text: &str) -> Option<[Length; 4]> {
    let mut p = Parser::new(text);
    let top = Length::next(key, &mut p)?;
    let mut side = |fallback| {
        if p.is_exhausted() {
            Some(fallback)
        } else {
            Length::next(key, &mut p)
        }
    };
    let right = side(top)?;
    let bottom = side(top)?;
    let left = side(right)?;
    p.expect_exhausted().ok()?;
    Some([top, right, bottom, left])
}

fn padding_css([top, right, bottom, left]: [Length; 4]) -> String {
    let count = if left != right {
        4
    } else if bottom != top {
        3
    } else if right != top {
        2
    } else {
        1
    };
    [top, right, bottom, left]
        .into_iter()
        .take(count)
        .map(Length::css)
        .collect::<Vec<_>>()
        .join(" ")
}

// Fixed point so settings, exports and preview hashes use the same precision.
fn weight(text: &str) -> Option<u32> {
    let mut p = Parser::new(text);
    let value = match p.next().ok()? {
        Token::Ident(name) if name.eq_ignore_ascii_case("normal") => 400.,
        Token::Ident(name) if name.eq_ignore_ascii_case("bold") => 700.,
        Token::Number { value, .. } if (1.0..=1000.0).contains(value) => *value,
        _ => return None,
    };
    p.expect_exhausted().ok()?;
    Some((value * 1000.).round() as u32)
}

fn weight_css(value: u32) -> String {
    (f64::from(value) / 1000.).to_string()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TaskStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    item_padding: Option<[Length; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_padding: Option<[Length; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    heading_weight: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    heading_hover: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    item_weight: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    active_weight: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hover_weight: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nav_size: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nav_guide: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nav_padding: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nav_margin: Option<Length>,
    pub size: Option<Length>,
    pub radius: Option<Length>,
    pub margin: Option<Length>,
    pub strike: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editing_indent: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_indent: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub numbering: Option<Numbering>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bullet_size: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bullet_radius: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bullet_pad: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bullet_border: Option<Border>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bullet_transform: Option<Transform>,
}

impl TaskStyle {
    pub fn navigation_padding(self, folder: bool, em: f32) -> Option<[f32; 4]> {
        let padding = if folder {
            self.parent_padding.or(self.item_padding)
        } else {
            self.item_padding
        };
        padding.map(|sides| sides.map(|side| side.pixels(em, 16., 0.).clamp(0., 64.)))
    }

    pub fn heading_weights(self) -> [f32; 2] {
        let base = self.heading_weight.unwrap_or(600_000);
        [base, self.heading_hover.unwrap_or(base)].map(|w| (w as f32 / 1000.).clamp(1., 1000.))
    }

    pub fn navigation_weights(self) -> [f32; 3] {
        let base = self.item_weight.unwrap_or(400_000);
        [
            base,
            self.active_weight.unwrap_or(base),
            self.hover_weight.unwrap_or(base),
        ]
        .map(|w| (w as f32 / 1000.).clamp(1., 1000.))
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn editor_step(self, live: bool, em: f32) -> Option<f32> {
        let custom = if live {
            self.editing_indent
        } else {
            self.source_indent
        };
        custom
            .or(self.indent)
            .map(|v| v.pixels(em, 16., 0.).clamp(0., 64.))
    }

    pub fn count(&self) -> usize {
        [
            self.item_padding.is_some(),
            self.parent_padding.is_some(),
            self.heading_weight.is_some(),
            self.heading_hover.is_some(),
            self.item_weight.is_some(),
            self.active_weight.is_some(),
            self.hover_weight.is_some(),
            self.nav_size.is_some(),
            self.nav_guide.is_some(),
            self.nav_padding.is_some(),
            self.nav_margin.is_some(),
            self.size.is_some(),
            self.radius.is_some(),
            self.margin.is_some(),
            self.strike.is_some(),
            self.indent.is_some(),
            self.editing_indent.is_some(),
            self.source_indent.is_some(),
            self.spacing.is_some(),
            self.numbering.is_some(),
            self.bullet_size.is_some(),
            self.bullet_radius.is_some(),
            self.bullet_pad.is_some(),
            self.bullet_border.is_some(),
            self.bullet_transform.is_some(),
        ]
        .into_iter()
        .filter(|b| *b)
        .count()
    }

    pub fn merge(&mut self, other: Self) {
        self.item_padding = other.item_padding.or(self.item_padding);
        self.parent_padding = other.parent_padding.or(self.parent_padding);
        self.heading_weight = other.heading_weight.or(self.heading_weight);
        self.heading_hover = other.heading_hover.or(self.heading_hover);
        self.item_weight = other.item_weight.or(self.item_weight);
        self.active_weight = other.active_weight.or(self.active_weight);
        self.hover_weight = other.hover_weight.or(self.hover_weight);
        self.nav_size = other.nav_size.or(self.nav_size);
        self.nav_guide = other.nav_guide.or(self.nav_guide);
        self.nav_padding = other.nav_padding.or(self.nav_padding);
        self.nav_margin = other.nav_margin.or(self.nav_margin);
        self.size = other.size.or(self.size);
        self.radius = other.radius.or(self.radius);
        self.margin = other.margin.or(self.margin);
        self.strike = other.strike.or(self.strike);
        self.indent = other.indent.or(self.indent);
        self.editing_indent = other.editing_indent.or(self.editing_indent);
        self.source_indent = other.source_indent.or(self.source_indent);
        self.spacing = other.spacing.or(self.spacing);
        self.numbering = other.numbering.or(self.numbering);
        self.bullet_size = other.bullet_size.or(self.bullet_size);
        self.bullet_radius = other.bullet_radius.or(self.bullet_radius);
        self.bullet_pad = other.bullet_pad.or(self.bullet_pad);
        self.bullet_border = other.bullet_border.or(self.bullet_border);
        self.bullet_transform = other.bullet_transform.or(self.bullet_transform);
    }

    pub fn css(self, key: &str) -> Option<String> {
        match key {
            BULLET_BORDER => self.bullet_border.map(Border::css),
            BULLET_TRANSFORM => self.bullet_transform.map(Transform::css),
            BULLET_SIZE => self.bullet_size.map(Length::css),
            BULLET_RADIUS => self.bullet_radius.map(Length::css),
            BULLET_PAD => self.bullet_pad.map(Length::css),
            ITEM_PADDING => self.item_padding.map(padding_css),
            PARENT_PADDING => self.parent_padding.map(padding_css),
            HEADING => self.heading_weight.map(weight_css),
            HEADING_HOVER => self.heading_hover.map(weight_css),
            ITEM_WEIGHT => self.item_weight.map(weight_css),
            ACTIVE_WEIGHT => self.active_weight.map(weight_css),
            HOVER_WEIGHT => self.hover_weight.map(weight_css),
            NAV_SIZE => self.nav_size.map(Length::css),
            NAV_GUIDE => self.nav_guide.map(Length::css),
            NAV_PADDING => self.nav_padding.map(Length::css),
            NAV_MARGIN => self.nav_margin.map(Length::css),
            INDENT => self.indent.map(Length::css),
            EDITING => self.editing_indent.map(Length::css),
            SOURCE => self.source_indent.map(Length::css),
            SPACING => self.spacing.map(Length::css),
            NUMBERED => self.numbering.map(|v| v.css().to_owned()),
            SIZE => self.size.map(Length::css),
            RADIUS => self.radius.map(Length::css),
            MARGIN => self.margin.map(Length::css),
            DECORATION => self
                .strike
                .map(|b| if b { "line-through" } else { "none" }.to_owned()),
            _ => None,
        }
    }

    pub(super) fn set(&mut self, key: &str, value: &str) -> Result<(), &'static str> {
        if matches!(key, ITEM_PADDING | PARENT_PADDING) {
            let parsed = item_padding(key, value).ok_or("unsupportedPadding")?;
            if key == ITEM_PADDING {
                self.item_padding = Some(parsed);
            } else {
                self.parent_padding = Some(parsed);
            }
        } else if matches!(
            key,
            ITEM_WEIGHT | ACTIVE_WEIGHT | HOVER_WEIGHT | HEADING | HEADING_HOVER
        ) {
            let parsed = weight(value).ok_or("unsupportedWeight")?;
            match key {
                HEADING => self.heading_weight = Some(parsed),
                HEADING_HOVER => self.heading_hover = Some(parsed),
                ACTIVE_WEIGHT => self.active_weight = Some(parsed),
                HOVER_WEIGHT => self.hover_weight = Some(parsed),
                _ => self.item_weight = Some(parsed),
            }
        } else if key == BULLET_BORDER {
            self.bullet_border = Some(Border::parse(value).ok_or("unsupportedBulletBorder")?);
        } else if key == BULLET_TRANSFORM {
            self.bullet_transform =
                Some(Transform::parse(value).ok_or("unsupportedBulletTransform")?);
        } else if key == NUMBERED {
            self.numbering = Some(match value.trim().to_ascii_lowercase().as_str() {
                "decimal" => Numbering::Decimal,
                "decimal-leading-zero" => Numbering::DecimalLeadingZero,
                "lower-alpha" | "lower-latin" => Numbering::LowerAlpha,
                "upper-alpha" | "upper-latin" => Numbering::UpperAlpha,
                "lower-roman" => Numbering::LowerRoman,
                "upper-roman" => Numbering::UpperRoman,
                "none" => Numbering::None,
                _ => return Err("unsupportedNumbering"),
            });
        } else if key == DECORATION {
            self.strike = Some(match value.trim().to_ascii_lowercase().as_str() {
                "line-through" => true,
                "none" => false,
                _ => return Err("unsupportedDecoration"),
            });
        } else {
            let length = Length::parse(key, value.trim()).ok_or("unsupportedLength")?;
            match key {
                BULLET_SIZE => self.bullet_size = Some(length),
                BULLET_RADIUS => self.bullet_radius = Some(length),
                BULLET_PAD => self.bullet_pad = Some(length),
                NAV_SIZE => self.nav_size = Some(length),
                NAV_GUIDE => self.nav_guide = Some(length),
                NAV_PADDING => self.nav_padding = Some(length),
                NAV_MARGIN => self.nav_margin = Some(length),
                INDENT => self.indent = Some(length),
                EDITING => self.editing_indent = Some(length),
                SOURCE => self.source_indent = Some(length),
                SPACING => self.spacing = Some(length),
                SIZE => self.size = Some(length),
                RADIUS => self.radius = Some(length),
                MARGIN => self.margin = Some(length),
                _ => return Err("unsupportedLength"),
            }
        }
        Ok(())
    }
}
