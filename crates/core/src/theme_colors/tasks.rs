use super::*;
use cssparser::Token;

mod bullet;
pub(super) mod calculation;
mod link_filter;
mod width;
use width::FileWidth;
mod shadow;
pub use bullet::BorderStyle;
use bullet::{Border, Transform};
use shadow::Shadows;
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
const PARAGRAPH_SPACING: &str = "--p-spacing";
const HEADING_SPACING: &str = "--heading-spacing";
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
const PROFILE_SIZE: &str = "--vault-profile-font-size";
const PROFILE_WEIGHT: &str = "--vault-profile-font-weight";
const PROFILE_DISPLAY: &str = "--vault-profile-display";
const ACTIONS_DISPLAY: &str = "--vault-profile-actions-display";
const RIBBON_WIDTH: &str = "--ribbon-width";
const RIBBON_PADDING: &str = "--ribbon-padding";
const SIDEBAR_TEXT: &str = "--sidebar-tab-text-display";
const STACK_SHADOW: &str = "--tab-stacked-shadow";
const STACK_PANE: &str = "--tab-stacked-pane-width";
const STACK_WIDTH: &str = "--tab-stacked-header-width";
const STACK_SIZE: &str = "--tab-stacked-font-size";
const STACK_WEIGHT: &str = "--tab-stacked-font-weight";
const STACK_CASE: &str = "--tab-stacked-text-transform";
const STACK_ALIGN: &str = "--tab-stacked-text-align";
const STACK_WRITING: &str = "--tab-stacked-text-writing-mode";
pub const STACK_KEYS: [&str; 8] = [
    STACK_SHADOW,
    STACK_PANE,
    STACK_WIDTH,
    STACK_SIZE,
    STACK_WEIGHT,
    STACK_CASE,
    STACK_ALIGN,
    STACK_WRITING,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum StackWriting {
    #[default]
    VerticalRl,
    VerticalLr,
    SidewaysRl,
    SidewaysLr,
    HorizontalTb,
}

impl StackWriting {
    fn css(self) -> &'static str {
        match self {
            Self::VerticalRl => "vertical-rl",
            Self::VerticalLr => "vertical-lr",
            Self::SidewaysRl => "sideways-rl",
            Self::SidewaysLr => "sideways-lr",
            Self::HorizontalTb => "horizontal-tb",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum StackAlign {
    #[default]
    Start,
    Center,
    End,
    Left,
    Right,
}

impl StackAlign {
    fn css(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Center => "center",
            Self::End => "end",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum StackCase {
    #[default]
    None,
    Uppercase,
    Lowercase,
}

impl StackCase {
    fn css(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Uppercase => "uppercase",
            Self::Lowercase => "lowercase",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackMetrics {
    pub header_width: u32,
    #[serde(serialize_with = "pane_css")]
    pane_width: Length,
    #[serde(serialize_with = "shadow::serialize_css")]
    shadow: Shadows,
    pub font_size: u32,
    pub font_weight: u32,
    pub text_transform: &'static str,
    pub text_align: &'static str,
    pub writing_mode: &'static str,
}

fn pane_css<S: serde::Serializer>(width: &Length, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&width.css())
}

impl Default for StackMetrics {
    fn default() -> Self {
        TaskStyle::default().stack_metrics()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct StackWidths {
    pub group: f32,
    pub reserved: f32,
    pub editor: f32,
    pub capacity: usize,
}

impl StackMetrics {
    pub fn shadows(self, ink: u32) -> impl Iterator<Item = (bool, u32, [f32; 4])> {
        self.shadow.resolve(self.font_size as f32, ink)
    }

    pub fn stack_widths(self, group_width: f32, count: usize) -> StackWidths {
        let group = if group_width.is_finite() {
            group_width.max(0.)
        } else {
            0.
        };
        let reserved = self.pane_reserve(group);
        let capacity = (((group - reserved) / self.header_width as f32) as usize)
            .max(1)
            .min(count);
        let editor = (group - self.header_width as f32 * capacity as f32).max(0.);
        StackWidths {
            group,
            reserved,
            editor,
            capacity,
        }
    }

    /// Reserve room for the editor before fitting whole headers. The editor
    /// fills any leftover space when there are fewer tabs than will fit.
    pub fn pane_reserve(self, group_width: f32) -> f32 {
        let span = group_width.max(0.);
        self.pane_width
            .pixels(self.font_size as f32, 16., span)
            .max(120.)
            .min((span - self.header_width as f32).max(0.))
    }

    pub fn display(self, text: &str) -> String {
        match self.text_transform {
            "uppercase" => text.to_uppercase(),
            "lowercase" => text.to_lowercase(),
            _ => text.to_owned(),
        }
    }
}

const TAB_WIDTH: &str = "--tab-width";
const TAB_MAX_WIDTH: &str = "--tab-max-width";
const TAB_FONT_SIZE: &str = "--tab-font-size";
const TAB_CURVE: &str = "--tab-curve";
const TAB_RADIUS: &str = "--tab-radius";
const TAB_RADIUS_ACTIVE: &str = "--tab-radius-active";
const TAB_OUTLINE_WIDTH: &str = "--tab-outline-width";
const TAB_FONT_WEIGHT: &str = "--tab-font-weight";
pub const TAB_KEYS: [&str; 8] = [
    TAB_CURVE,
    TAB_WIDTH,
    TAB_MAX_WIDTH,
    TAB_FONT_SIZE,
    TAB_RADIUS,
    TAB_RADIUS_ACTIVE,
    TAB_OUTLINE_WIDTH,
    TAB_FONT_WEIGHT,
];

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabMetrics {
    pub min_width: f32,
    pub width: f32,
    pub max_width: f32,
    pub font_size: Option<f32>,
    pub font_weight: Option<f32>,
    pub radius: Option<f32>,
    pub active_radius: Option<f32>,
    pub curve: f32,
    pub outline_width: f32,
}

const GRAPH_WIDTH: &str = "--graph-controls-width";
const FILE_BORDER: &str = "--file-header-border";
const FILE_FOLD: &str = "--file-folding-offset";
const FILE_MARGINS: &str = "--file-margins";
const FILE_WIDTH: &str = "--file-line-width";
const TEXT_SIZE: &str = "--font-text-size";
const FILE_SIZE: &str = "--file-header-font-size";
const FILE_WEIGHT: &str = "--file-header-font-weight";
const FILE_JUSTIFY: &str = "--file-header-justify";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum HeaderJustify {
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

impl HeaderJustify {
    fn css(self) -> &'static str {
        match self {
            Self::FlexStart => "flex-start",
            Self::Center => "center",
            Self::FlexEnd => "flex-end",
            Self::SpaceBetween => "space-between",
            Self::SpaceAround => "space-around",
            Self::SpaceEvenly => "space-evenly",
        }
    }
}
const SEARCH_ICON: &str = "--search-icon-size";
const SEARCH_CLEAR: &str = "--search-clear-button-size";
pub const LINE_HEIGHT: &str = "--line-height-normal";
pub const HEADING_HEIGHTS: [&str; 6] = [
    "--h1-line-height",
    "--h2-line-height",
    "--h3-line-height",
    "--h4-line-height",
    "--h5-line-height",
    "--h6-line-height",
];
pub const HEADING_SIZES: [&str; 6] = [
    "--h1-size",
    "--h2-size",
    "--h3-size",
    "--h4-size",
    "--h5-size",
    "--h6-size",
];
pub const HEADING_WEIGHTS: [&str; 6] = [
    "--h1-weight",
    "--h2-weight",
    "--h3-weight",
    "--h4-weight",
    "--h5-weight",
    "--h6-weight",
];
pub const HEADING_STYLES: [&str; 6] = [
    "--h1-style",
    "--h2-style",
    "--h3-style",
    "--h4-style",
    "--h5-style",
    "--h6-style",
];
pub const TITLE_SIZE: &str = "--inline-title-size";
pub const TITLE_WEIGHT: &str = "--inline-title-weight";
pub const TITLE_STYLE: &str = "--inline-title-style";
pub const TITLE_HEIGHT: &str = "--inline-title-line-height";
pub const TITLE_MARGIN: &str = "--inline-title-margin-bottom";
pub const TITLE_KEYS: [&str; 5] = [
    TITLE_SIZE,
    TITLE_WEIGHT,
    TITLE_STYLE,
    TITLE_HEIGHT,
    TITLE_MARGIN,
];
const QUOTE_BORDER: &str = "--blockquote-border-thickness";
const QUOTE_STYLE: &str = "--blockquote-font-style";
const STATUS_SIZE: &str = "--status-bar-font-size";
const STATUS_BORDER: &str = "--status-bar-border-width";
const STATUS_RADIUS: &str = "--status-bar-radius";

const STATUS_POSITION: &str = "--status-bar-position";
const STATUS_SCROLL: &str = "--status-bar-scroll-padding";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum StatusPosition {
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

impl StatusPosition {
    fn css(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Relative => "relative",
            Self::Absolute => "absolute",
            Self::Fixed => "fixed",
            Self::Sticky => "sticky",
        }
    }
}

fn no_link_decorations(values: &[Option<bool>; 4]) -> bool {
    values.iter().all(Option::is_none)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum LinkLine {
    Wavy,
    Dotted,
    Dashed,
    Double,
}

impl LinkLine {
    fn css(self) -> &'static str {
        match self {
            Self::Wavy => "wavy",
            Self::Dotted => "dotted",
            Self::Dashed => "dashed",
            Self::Double => "double",
        }
    }
}

fn no_link_widths(values: &[Option<Length>; 4]) -> bool {
    values.iter().all(Option::is_none)
}

fn no_link_colors(values: &[Option<u32>; 4]) -> bool {
    values.iter().all(Option::is_none)
}

fn no_link_lines(values: &[Option<LinkLine>; 4]) -> bool {
    values.iter().all(Option::is_none)
}

const LINK_DECORATIONS: [&str; 4] = [
    "--link-decoration",
    "--link-decoration-hover",
    "--link-external-decoration",
    "--link-external-decoration-hover",
];

const LINK_WEIGHT: &str = "--link-weight";
const LINK_WIDTH: &str = "--link-decoration-thickness";
const MISSING_OPACITY: &str = "--link-unresolved-opacity";
const MISSING_STYLE: &str = "--link-unresolved-decoration-style";
const MISSING_FILTER: &str = "--link-unresolved-filter";
pub const FONT_WEIGHTS: [&str; 12] = [
    "--font-thin",
    "--font-extralight",
    "--font-light",
    "--font-normal",
    "--font-medium",
    "--font-semibold",
    "--font-bold",
    "--font-extrabold",
    "--font-black",
    "--font-weight",
    "--bold-weight",
    "--bold-modifier",
];

pub const TASK_KEYS: [&str; 119] = [
    FONT_WEIGHTS[0],
    FONT_WEIGHTS[1],
    FONT_WEIGHTS[2],
    FONT_WEIGHTS[3],
    FONT_WEIGHTS[4],
    FONT_WEIGHTS[5],
    FONT_WEIGHTS[6],
    FONT_WEIGHTS[7],
    FONT_WEIGHTS[8],
    FONT_WEIGHTS[9],
    FONT_WEIGHTS[10],
    FONT_WEIGHTS[11],
    MISSING_FILTER,
    LINK_WEIGHT,
    LINK_WIDTH,
    MISSING_OPACITY,
    MISSING_STYLE,
    LINK_DECORATIONS[0],
    LINK_DECORATIONS[1],
    LINK_DECORATIONS[2],
    LINK_DECORATIONS[3],
    HEADING_HEIGHTS[0],
    HEADING_HEIGHTS[1],
    HEADING_HEIGHTS[2],
    HEADING_HEIGHTS[3],
    HEADING_HEIGHTS[4],
    HEADING_HEIGHTS[5],
    QUOTE_BORDER,
    QUOTE_STYLE,
    STATUS_POSITION,
    STATUS_SCROLL,
    STATUS_SIZE,
    STATUS_BORDER,
    STATUS_RADIUS,
    STACK_SHADOW,
    STACK_PANE,
    STACK_WIDTH,
    STACK_SIZE,
    STACK_WEIGHT,
    STACK_CASE,
    STACK_ALIGN,
    STACK_WRITING,
    TITLE_SIZE,
    TITLE_WEIGHT,
    TITLE_STYLE,
    TITLE_HEIGHT,
    TITLE_MARGIN,
    HEADING_SIZES[0],
    HEADING_SIZES[1],
    HEADING_SIZES[2],
    HEADING_SIZES[3],
    HEADING_SIZES[4],
    HEADING_SIZES[5],
    HEADING_WEIGHTS[0],
    HEADING_WEIGHTS[1],
    HEADING_WEIGHTS[2],
    HEADING_WEIGHTS[3],
    HEADING_WEIGHTS[4],
    HEADING_WEIGHTS[5],
    HEADING_STYLES[0],
    HEADING_STYLES[1],
    HEADING_STYLES[2],
    HEADING_STYLES[3],
    HEADING_STYLES[4],
    HEADING_STYLES[5],
    LINE_HEIGHT,
    TAB_CURVE,
    TAB_WIDTH,
    TAB_MAX_WIDTH,
    TAB_FONT_SIZE,
    TAB_RADIUS,
    TAB_RADIUS_ACTIVE,
    TAB_OUTLINE_WIDTH,
    TAB_FONT_WEIGHT,
    GRAPH_WIDTH,
    FILE_BORDER,
    FILE_FOLD,
    FILE_MARGINS,
    FILE_WIDTH,
    TEXT_SIZE,
    FILE_SIZE,
    FILE_WEIGHT,
    FILE_JUSTIFY,
    SEARCH_ICON,
    SEARCH_CLEAR,
    SIDEBAR_TEXT,
    RIBBON_WIDTH,
    RIBBON_PADDING,
    PROFILE_SIZE,
    PROFILE_WEIGHT,
    PROFILE_DISPLAY,
    ACTIONS_DISPLAY,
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
    HEADING_SPACING,
    PARAGRAPH_SPACING,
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
    Ch,
    Vw,
    Vh,
    Vmin,
    Vmax,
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

    pub(super) fn next(key: &str, p: &mut Parser<'_>) -> Option<Self> {
        let (amount, unit) = calculation::length(p)?;
        if matches!(
            unit,
            Unit::Ch | Unit::Vw | Unit::Vh | Unit::Vmin | Unit::Vmax
        ) && key != FILE_WIDTH
        {
            return None;
        }
        if unit == Unit::Percent
            && !matches!(
                key,
                LINK_WIDTH
                    | FILE_WIDTH
                    | STACK_SIZE
                    | STACK_PANE
                    | TAB_CURVE
                    | TAB_RADIUS
                    | TAB_RADIUS_ACTIVE
                    | TAB_FONT_SIZE
                    | STATUS_SIZE
                    | RADIUS
                    | BULLET_RADIUS
                    | BULLET_TRANSFORM
                    | LINE_HEIGHT
                    | TITLE_SIZE
                    | TEXT_SIZE
                    | FILE_SIZE
            )
            && !HEADING_SIZES.contains(&key)
        {
            return None;
        }
        if !amount.is_finite()
            || amount.abs() > 10000.
            || (!matches!(key, MARGIN | BULLET_TRANSFORM | STACK_SHADOW) && amount < 0.)
        {
            return None;
        }
        let thousandths = (amount * 1000.).round() as i32;
        if matches!(
            key,
            STACK_SIZE
                | STACK_WIDTH
                | STACK_PANE
                | TAB_WIDTH
                | TAB_MAX_WIDTH
                | TAB_FONT_SIZE
                | STATUS_SIZE
                | SIZE
                | NAV_SIZE
                | PROFILE_SIZE
                | RIBBON_WIDTH
                | GRAPH_WIDTH
                | FILE_WIDTH
                | TEXT_SIZE
                | FILE_SIZE
                | SEARCH_ICON
                | SEARCH_CLEAR
                | LINE_HEIGHT
        ) && thousandths == 0
        {
            return None;
        }
        Some(Self { thousandths, unit })
    }

    pub fn pixels(self, em: f32, rem: f32, side: f32) -> f32 {
        let factor = match self.unit {
            Unit::Px => 1.,
            Unit::Em => em,
            Unit::Rem => rem,
            Unit::Percent | Unit::Vw | Unit::Vh | Unit::Vmin | Unit::Vmax => side / 100.,
            Unit::Ch => side,
        };
        self.thousandths as f32 * factor / 1000.
    }

    pub(super) fn css(self) -> String {
        let suffix = match self.unit {
            Unit::Px => "px",
            Unit::Em => "em",
            Unit::Rem => "rem",
            Unit::Percent => "%",
            Unit::Vw => "vw",
            Unit::Vh => "vh",
            Unit::Vmin => "vmin",
            Unit::Vmax => "vmax",
            Unit::Ch => "ch",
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
fn no_font_weights(values: &[Option<i32>; 12]) -> bool {
    values.iter().all(Option::is_none)
}

fn weight(text: &str) -> Option<u32> {
    let mut p = Parser::new(text);
    let value: f32 = match p.next().ok()? {
        Token::Ident(name) if name.eq_ignore_ascii_case("normal") => 400.,
        Token::Ident(name) if name.eq_ignore_ascii_case("bold") => 700.,
        Token::Number { .. } | Token::Function(_) => {
            let value = calculation::number(text).filter(|v| (1.0..=1000.0).contains(v))?;
            return Some((value * 1000.).round() as u32);
        }
        _ => return None,
    };
    p.expect_exhausted().ok()?;
    Some((value * 1000.).round() as u32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum UiDisplay {
    None,
    Flex,
    InlineFlex,
    Inline,
    InlineBlock,
    Block,
}

impl UiDisplay {
    fn css(self) -> String {
        match self {
            Self::None => "none",
            Self::Flex => "flex",
            Self::InlineFlex => "inline-flex",
            Self::Inline => "inline",
            Self::InlineBlock => "inline-block",
            Self::Block => "block",
        }
        .into()
    }
}

fn weight_css(value: u32) -> String {
    (f64::from(value) / 1000.).to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum LineHeight {
    Ratio(u32),
    Size(Length),
}

impl LineHeight {
    fn parse(text: &str) -> Option<Self> {
        if let Some(ratio) = calculation::number(text) {
            if !ratio.is_finite() || !(0.001..=10000.).contains(&ratio) {
                return None;
            }
            return Some(Self::Ratio((ratio * 1000.).round() as u32));
        }
        Length::parse(LINE_HEIGHT, text).map(Self::Size)
    }

    fn css(self) -> String {
        match self {
            Self::Ratio(n) => (f64::from(n) / 1000.).to_string(),
            Self::Size(length) => length.css(),
        }
    }

    fn resolve(self, em: f32) -> f32 {
        let em = em.max(1.);
        let ratio = match self {
            Self::Ratio(n) => n as f32 / 1000.,
            Self::Size(length) => length.pixels(em, 16., em) / em,
        };
        let bounds = crate::Appearance::LINE_HEIGHT;
        ratio.clamp(
            f32::from(*bounds.start()) / 100.,
            f32::from(*bounds.end()) / 100.,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TaskStyle {
    #[serde(skip_serializing_if = "no_font_weights")]
    font_weights: [Option<i32>; 12],
    #[serde(skip_serializing_if = "Option::is_none")]
    file_border: Option<Border>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_fold: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_margins: Option<[Length; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_width: Option<FileWidth>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text_size: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_size: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_weight: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_justify: Option<HeaderJustify>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title_size: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title_weight: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title_italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title_height: Option<LineHeight>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title_margin: Option<Length>,
    #[serde(skip_serializing_if = "no_headings")]
    heading_heights: [Option<LineHeight>; 6],
    #[serde(skip_serializing_if = "no_headings")]
    heading_sizes: [Option<Length>; 6],
    #[serde(skip_serializing_if = "no_headings")]
    heading_weights: [Option<u32>; 6],
    #[serde(skip_serializing_if = "no_headings")]
    heading_italics: [Option<bool>; 6],
    #[serde(skip_serializing_if = "Option::is_none")]
    line_height: Option<LineHeight>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack_shadow: Option<Shadows>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack_pane: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack_width: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack_size: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack_weight: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack_case: Option<StackCase>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack_align: Option<StackAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack_writing: Option<StackWriting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tab_width: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tab_max_width: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tab_font_size: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quote_border: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quote_italic: Option<bool>,
    #[serde(skip_serializing_if = "no_link_decorations")]
    link_decorations: [Option<bool>; 4],
    #[serde(skip_serializing_if = "no_link_lines")]
    link_lines: [Option<LinkLine>; 4],
    #[serde(skip_serializing_if = "no_link_widths")]
    link_widths: [Option<Length>; 4],
    #[serde(skip_serializing_if = "no_link_colors")]
    link_colors: [Option<u32>; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    link_weight: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    link_width: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    missing_opacity: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    missing_wavy: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    missing_pattern: Option<BorderStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    missing_filter: Option<link_filter::Filters>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status_size: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status_position: Option<StatusPosition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status_scroll: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status_border: Option<[Length; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status_radius: Option<[Length; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tab_curve: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tab_radius: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tab_radius_active: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tab_outline_width: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tab_font_weight: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    graph_width: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    search_icon: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    search_clear: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sidebar_text: Option<UiDisplay>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ribbon_width: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ribbon_padding: Option<[Length; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_display: Option<UiDisplay>,
    #[serde(skip_serializing_if = "Option::is_none")]
    actions_display: Option<UiDisplay>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_size: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_weight: Option<u32>,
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
    pub heading_spacing: Option<Length>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paragraph_spacing: Option<Length>,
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

fn no_headings<T>(values: &[Option<T>; 6]) -> bool {
    values.iter().all(Option::is_none)
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InlineTitle {
    pub font_size_px: f32,
    pub font_weight: f32,
    pub italic: bool,
    pub line_height: Option<f32>,
    pub margin_bottom_px: Option<f32>,
}

fn italic(value: &str) -> Result<bool, &'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "italic" => Ok(true),
        "normal" => Ok(false),
        _ => Err("unsupportedFontStyle"),
    }
}

impl TaskStyle {
    pub fn inline_title(&self, font: u8) -> InlineTitle {
        let em = f32::from(font);
        let size = self.title_size.map_or_else(
            || (em * 1.65).clamp(20., 40.),
            |v| v.pixels(em, 16., em).clamp(8., 96.),
        );
        InlineTitle {
            font_size_px: size,
            font_weight: (self.title_weight.unwrap_or(600000) as f32 / 1000.).clamp(1., 1000.),
            italic: self.title_italic.unwrap_or(false),
            line_height: self.title_height.map(|v| v.resolve(size)),
            margin_bottom_px: self
                .title_margin
                .map(|v| v.pixels(size, 16., 0.).clamp(0., 128.)),
        }
    }

    /// Relative to the final heading size, including a theme size override.
    pub fn heading_line_height(&self, level: usize, size: f32) -> Option<f32> {
        let height = (*self.heading_heights.get(level.checked_sub(1)?)?)?;
        Some(height.resolve(size))
    }

    pub fn heading_size(&self, level: usize, em: f32) -> Option<f32> {
        let size = (*self.heading_sizes.get(level.checked_sub(1)?)?)?;
        Some(size.pixels(em, 16., em).clamp(8., 96.))
    }

    pub fn heading_weight(&self, level: usize) -> Option<f32> {
        let value = (*self.heading_weights.get(level.checked_sub(1)?)?)?;
        Some((value as f32 / 1000.).clamp(1., 1000.))
    }

    pub fn heading_italic(&self, level: usize) -> Option<bool> {
        *self.heading_italics.get(level.checked_sub(1)?)?
    }

    pub fn navigation_padding(self, folder: bool, em: f32) -> Option<[f32; 4]> {
        let padding = if folder {
            self.parent_padding.or(self.item_padding)
        } else {
            self.item_padding
        };
        padding.map(|sides| sides.map(|side| side.pixels(em, 16., 0.).clamp(0., 64.)))
    }

    pub fn ribbon_dimensions(self) -> (f32, [f32; 4]) {
        // Reserve one pixel for the divider and a full 32px button hit target.
        let width = self
            .ribbon_width
            .map_or(43., |v| v.pixels(18., 16., 0.).clamp(33., 160.));
        let mut sides = self.ribbon_padding.map_or([8., 0., 8., 0.], |sides| {
            sides.map(|v| v.pixels(18., 16., 0.).clamp(0., 64.))
        });
        let horizontal = sides[1] + sides[3];
        if horizontal > width - 33. {
            let ratio = (width - 33.) / horizontal;
            sides[1] *= ratio;
            sides[3] *= ratio;
        }
        (width, sides)
    }

    pub fn line_height(self, font: u8) -> Option<f32> {
        self.line_height
            .map(|height| height.resolve(f32::from(font)))
    }

    pub fn stack_metrics(self) -> StackMetrics {
        let font = self
            .stack_size
            .map_or(14., |v| v.pixels(14., 16., 14.).round().clamp(9., 24.));
        let width = self.stack_width.map_or(32., |v| v.pixels(font, 16., 0.));
        StackMetrics {
            shadow: self.stack_shadow.unwrap_or_default(),
            pane_width: self.stack_pane.unwrap_or(Length {
                thousandths: 220_000,
                unit: Unit::Px,
            }),
            header_width: width.round().clamp((font + 8.).max(28.), 96.) as u32,
            font_size: font as u32,
            font_weight: (self.stack_weight.unwrap_or(400_000) as f32 / 1000.).round() as u32,
            text_transform: self.stack_case.unwrap_or_default().css(),
            text_align: self.stack_align.unwrap_or_default().css(),
            writing_mode: self.stack_writing.unwrap_or_default().css(),
        }
    }

    pub fn status_position(self, font: f32) -> (&'static str, Option<f32>) {
        (
            self.status_position.unwrap_or(StatusPosition::Static).css(),
            self.status_scroll
                .map(|value| value.pixels(font, 16., 0.).clamp(0., 128.)),
        )
    }

    pub fn link_weight(&self) -> Option<f32> {
        self.link_weight
            .map(|n| (n as f32 / 1000.).clamp(1., 1000.))
    }
    pub fn link_width(&self, em: f32) -> f32 {
        self.link_width
            .map_or(1., |len| len.pixels(em, 16., em).clamp(0., 32.))
    }
    fn decoration_index(&self, external: bool, hover: bool) -> usize {
        let start = usize::from(external) * 2;
        start + usize::from(hover && self.link_decorations[start + 1].is_some())
    }
    pub fn link_line_color(&self, external: bool, hover: bool) -> Option<u32> {
        self.link_colors[self.decoration_index(external, hover)]
    }
    pub fn link_width_for(&self, external: bool, hover: bool, em: f32) -> f32 {
        let i = self.decoration_index(external, hover);
        self.link_widths[i].map_or_else(
            || self.link_width(em),
            |v| v.pixels(em, 16., em).clamp(0., 32.),
        )
    }
    pub fn has_missing_opacity(&self) -> bool {
        self.missing_opacity.is_some()
    }
    pub fn missing_opacity(&self) -> f32 {
        f32::from(self.missing_opacity.unwrap_or(10000).min(10000)) / 10000.
    }
    pub fn filters_missing(&self) -> bool {
        self.missing_filter
            .as_ref()
            .is_some_and(link_filter::Filters::active)
    }
    pub fn missing_rgba(&self, mut color: [f32; 4]) -> [f32; 4] {
        if let Some(filters) = &self.missing_filter {
            color = filters.apply(color);
        }
        color[3] *= self.missing_opacity();
        color
    }
    pub fn missing_pattern(&self) -> Option<BorderStyle> {
        self.missing_pattern
    }
    pub fn missing_wavy(&self) -> Option<bool> {
        self.missing_wavy
    }
    pub fn link_line(
        &self,
        external: bool,
        hover: bool,
        missing: bool,
    ) -> (bool, Option<BorderStyle>) {
        if missing && let Some(wavy) = self.missing_wavy {
            return (wavy, self.missing_pattern);
        }
        match self.link_lines[self.decoration_index(external, hover)] {
            Some(LinkLine::Wavy) => (true, None),
            Some(LinkLine::Dotted) => (false, Some(BorderStyle::Dotted)),
            Some(LinkLine::Dashed) => (false, Some(BorderStyle::Dashed)),
            Some(LinkLine::Double) => (false, Some(BorderStyle::Double)),
            None => (false, None),
        }
    }

    pub fn link_underline(&self, external: bool, hover: bool) -> Option<bool> {
        let start = usize::from(external) * 2;
        self.link_decorations[start + usize::from(hover)].or(self.link_decorations[start])
    }

    pub fn blockquote(self, em: f32) -> (f32, bool) {
        (
            self.quote_border
                .map_or(2., |v| v.pixels(em, 16., 0.).clamp(0., 12.)),
            self.quote_italic.unwrap_or(false),
        )
    }

    pub fn status_metrics(self) -> (f32, [f32; 4], [f32; 4]) {
        let font = self
            .status_size
            .map_or(14., |v| v.pixels(14., 16., 14.).clamp(9., 24.));
        let resolve = |values: Option<[Length; 4]>, max| {
            values.map_or([0.; 4], |sides| {
                sides.map(|side| side.pixels(font, 16., 0.).clamp(0., max))
            })
        };
        (
            font,
            resolve(self.status_border, 8.),
            resolve(self.status_radius, 32.),
        )
    }

    pub fn tab_metrics(self) -> TabMetrics {
        let font_size = self
            .tab_font_size
            .map(|v| v.pixels(14., 16., 14.).clamp(9., 22.));
        let em = font_size.unwrap_or(14.);
        let width = self
            .tab_width
            .map(|v| v.pixels(em, 16., 0.).clamp(88., 640.));
        let max_width = self.tab_max_width.map_or_else(
            || width.unwrap_or(208.),
            |v| v.pixels(em, 16., 0.).clamp(88., 640.),
        );
        let width = width.unwrap_or(208.).min(max_width);
        let radius = |v: Length| v.pixels(em, 16., 36.).clamp(0., 18.);
        TabMetrics {
            min_width: width.min(112.),
            width,
            max_width,
            font_size,
            font_weight: self.tab_font_weight.map(|v| v as f32 / 1000.),
            curve: self.tab_curve.map_or(6., radius),
            radius: self.tab_radius.map(radius),
            active_radius: self.tab_radius_active.or(self.tab_radius).map(radius),
            outline_width: self
                .tab_outline_width
                .map_or(0., |v| v.pixels(em, 16., 0.).clamp(0., 4.)),
        }
    }

    pub fn folding_offset(&self, em: f32) -> Option<f32> {
        self.file_fold
            .map(|v| v.pixels(em, 16., 0.).clamp(14., 128.))
    }

    pub fn file_margins(&self, font: u8) -> Option<[f32; 4]> {
        self.file_margins
            .map(|sides| sides.map(|side| side.pixels(f32::from(font), 16., 0.).clamp(0., 128.)))
    }

    pub fn file_width(&self, font: u8) -> Option<u16> {
        self.file_width_at(font, None, None)
    }

    /// A percentage remains relative until the layout engine knows the pane width.
    pub fn file_width_fraction(&self) -> Option<f32> {
        match self.file_width? {
            FileWidth::Single(v) if v.unit == Unit::Percent => Some(v.pixels(0., 0., 1.).min(1.)),
            _ => None,
        }
    }

    pub fn file_width_uses_zero(&self) -> bool {
        self.file_width.is_some_and(FileWidth::uses_zero)
    }

    pub fn file_width_at(&self, font: u8, viewport: Option<f32>, zero: Option<f32>) -> Option<u16> {
        self.file_width_in_window(font, viewport, None, zero)
    }

    pub fn file_width_in_window(
        &self,
        font: u8,
        width: Option<f32>,
        height: Option<f32>,
        zero: Option<f32>,
    ) -> Option<u16> {
        self.file_width?.resolve(font, width, height, zero, None)
    }

    pub fn file_width_needs_pane(&self) -> bool {
        self.file_width.is_some_and(FileWidth::needs_pane)
    }

    pub fn file_width_in_pane(
        &self,
        font: u8,
        width: f32,
        height: f32,
        zero: Option<f32>,
        pane: f32,
    ) -> Option<u16> {
        self.file_width?
            .resolve(font, Some(width), Some(height), zero, Some(pane))
    }

    fn font_weight_at(&self, index: usize) -> Option<f32> {
        self.font_weights[index].map(|v| (v as f32 / 1000.).clamp(1., 1000.))
    }

    pub fn body_weight(&self) -> f32 {
        self.font_weight_at(9)
            .or_else(|| self.font_weight_at(3))
            .unwrap_or(400.)
    }

    pub fn semibold_weight(&self) -> f32 {
        self.font_weight_at(5).unwrap_or(600.)
    }

    pub fn strong_weight(&self, parent: f32) -> f32 {
        if let Some(value) = self.font_weight_at(10) {
            return value;
        }
        let delta = self.font_weights[11].map_or_else(
            || self.font_weight_at(6).unwrap_or(700.) - self.font_weight_at(3).unwrap_or(400.),
            |v| v as f32 / 1000.,
        );
        (parent + delta).clamp(1., 1000.)
    }

    pub fn text_size(&self) -> Option<u8> {
        self.text_size
            .map(|size| size.pixels(16., 16., 16.).round().clamp(10., 32.) as u8)
    }

    pub fn file_header(&self) -> (Option<f32>, Option<f32>, &'static str) {
        (
            self.file_size
                .map(|v| v.pixels(14., 16., 14.).clamp(8., 24.)),
            self.file_weight
                .map(|v| (v as f32 / 1000.).clamp(1., 1000.)),
            self.file_justify.unwrap_or(HeaderJustify::Center).css(),
        )
    }

    pub fn graph_width(self) -> f32 {
        self.graph_width
            .map_or(260., |v| v.pixels(14., 16., 0.).clamp(200., 640.))
    }

    pub fn search_sizes(self) -> [f32; 2] {
        [self.search_icon, self.search_clear]
            .map(|size| size.map_or(16., |v| v.pixels(14., 16., 0.).clamp(8., 24.)))
    }

    pub fn sidebar_labels(self) -> bool {
        !matches!(self.sidebar_text, None | Some(UiDisplay::None))
    }

    pub fn profile_visibility(self) -> (bool, bool) {
        let visible = self.profile_display != Some(UiDisplay::None);
        (
            visible,
            visible && self.actions_display != Some(UiDisplay::None),
        )
    }

    pub fn profile_font(self) -> (f32, f32) {
        let size = self
            .profile_size
            .map_or(14., |v| v.pixels(14., 16., 0.).clamp(8., 28.));
        let weight = self.profile_weight.unwrap_or(500_000) as f32 / 1000.;
        (size, weight.clamp(1., 1000.))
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
            self.title_size.is_some(),
            self.title_weight.is_some(),
            self.title_italic.is_some(),
            self.title_height.is_some(),
            self.title_margin.is_some(),
            self.line_height.is_some(),
            self.stack_shadow.is_some(),
            self.stack_pane.is_some(),
            self.stack_width.is_some(),
            self.stack_size.is_some(),
            self.stack_weight.is_some(),
            self.stack_case.is_some(),
            self.stack_align.is_some(),
            self.stack_writing.is_some(),
            self.tab_width.is_some(),
            self.tab_max_width.is_some(),
            self.tab_font_size.is_some(),
            self.link_weight.is_some(),
            self.link_width.is_some(),
            self.missing_opacity.is_some(),
            self.missing_wavy.is_some(),
            self.missing_filter.is_some(),
            self.quote_border.is_some(),
            self.quote_italic.is_some(),
            self.status_size.is_some(),
            self.status_position.is_some(),
            self.status_scroll.is_some(),
            self.status_border.is_some(),
            self.status_radius.is_some(),
            self.tab_curve.is_some(),
            self.tab_radius.is_some(),
            self.tab_radius_active.is_some(),
            self.tab_outline_width.is_some(),
            self.tab_font_weight.is_some(),
            self.graph_width.is_some(),
            self.file_border.is_some(),
            self.file_fold.is_some(),
            self.file_margins.is_some(),
            self.file_width.is_some(),
            self.text_size.is_some(),
            self.file_size.is_some(),
            self.file_weight.is_some(),
            self.file_justify.is_some(),
            self.search_icon.is_some(),
            self.search_clear.is_some(),
            self.sidebar_text.is_some(),
            self.ribbon_width.is_some(),
            self.ribbon_padding.is_some(),
            self.profile_display.is_some(),
            self.actions_display.is_some(),
            self.profile_size.is_some(),
            self.profile_weight.is_some(),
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
            self.heading_spacing.is_some(),
            self.paragraph_spacing.is_some(),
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
            + self.font_weights.iter().flatten().count()
            + self.heading_heights.iter().flatten().count()
            + self.heading_sizes.iter().flatten().count()
            + self.heading_weights.iter().flatten().count()
            + self.heading_italics.iter().flatten().count()
            + self.link_decorations.iter().flatten().count()
    }

    pub fn merge(&mut self, other: Self) {
        for (old, value) in self.font_weights.iter_mut().zip(other.font_weights) {
            *old = value.or(*old);
        }
        self.title_size = other.title_size.or(self.title_size);
        self.title_weight = other.title_weight.or(self.title_weight);
        self.title_italic = other.title_italic.or(self.title_italic);
        self.title_height = other.title_height.or(self.title_height);
        self.title_margin = other.title_margin.or(self.title_margin);
        for i in 0..6 {
            self.heading_heights[i] = other.heading_heights[i].or(self.heading_heights[i]);
            self.heading_sizes[i] = other.heading_sizes[i].or(self.heading_sizes[i]);
            self.heading_weights[i] = other.heading_weights[i].or(self.heading_weights[i]);
            self.heading_italics[i] = other.heading_italics[i].or(self.heading_italics[i]);
        }
        self.item_padding = other.item_padding.or(self.item_padding);
        self.parent_padding = other.parent_padding.or(self.parent_padding);
        self.heading_weight = other.heading_weight.or(self.heading_weight);
        self.heading_hover = other.heading_hover.or(self.heading_hover);
        self.item_weight = other.item_weight.or(self.item_weight);
        self.active_weight = other.active_weight.or(self.active_weight);
        self.hover_weight = other.hover_weight.or(self.hover_weight);
        self.line_height = other.line_height.or(self.line_height);
        self.stack_shadow = other.stack_shadow.or(self.stack_shadow);
        self.stack_pane = other.stack_pane.or(self.stack_pane);
        self.stack_width = other.stack_width.or(self.stack_width);
        self.stack_size = other.stack_size.or(self.stack_size);
        self.stack_weight = other.stack_weight.or(self.stack_weight);
        self.stack_case = other.stack_case.or(self.stack_case);
        self.stack_align = other.stack_align.or(self.stack_align);
        self.stack_writing = other.stack_writing.or(self.stack_writing);
        self.tab_width = other.tab_width.or(self.tab_width);
        self.tab_max_width = other.tab_max_width.or(self.tab_max_width);
        self.tab_font_size = other.tab_font_size.or(self.tab_font_size);
        self.link_weight = other.link_weight.or(self.link_weight);
        self.link_width = other.link_width.or(self.link_width);
        self.missing_opacity = other.missing_opacity.or(self.missing_opacity);
        if other.missing_wavy.is_some() {
            self.missing_wavy = other.missing_wavy;
            self.missing_pattern = other.missing_pattern;
        }
        self.missing_filter = other.missing_filter.or(self.missing_filter);
        self.quote_border = other.quote_border.or(self.quote_border);
        self.quote_italic = other.quote_italic.or(self.quote_italic);
        for (i, value) in other.link_decorations.into_iter().enumerate() {
            if value.is_some() {
                self.link_decorations[i] = value;
                self.link_lines[i] = other.link_lines[i];
                self.link_widths[i] = other.link_widths[i];
                self.link_colors[i] = other.link_colors[i];
            }
        }
        self.status_size = other.status_size.or(self.status_size);
        self.status_position = other.status_position.or(self.status_position);
        self.status_scroll = other.status_scroll.or(self.status_scroll);
        self.status_border = other.status_border.or(self.status_border);
        self.status_radius = other.status_radius.or(self.status_radius);
        self.tab_curve = other.tab_curve.or(self.tab_curve);
        self.tab_radius = other.tab_radius.or(self.tab_radius);
        self.tab_radius_active = other.tab_radius_active.or(self.tab_radius_active);
        self.tab_outline_width = other.tab_outline_width.or(self.tab_outline_width);
        self.tab_font_weight = other.tab_font_weight.or(self.tab_font_weight);
        self.graph_width = other.graph_width.or(self.graph_width);
        self.file_border = other.file_border.or(self.file_border);
        self.file_fold = other.file_fold.or(self.file_fold);
        self.file_margins = other.file_margins.or(self.file_margins);
        self.file_width = other.file_width.or(self.file_width);
        self.text_size = other.text_size.or(self.text_size);
        self.file_size = other.file_size.or(self.file_size);
        self.file_weight = other.file_weight.or(self.file_weight);
        self.file_justify = other.file_justify.or(self.file_justify);
        self.search_icon = other.search_icon.or(self.search_icon);
        self.search_clear = other.search_clear.or(self.search_clear);
        self.sidebar_text = other.sidebar_text.or(self.sidebar_text);
        self.ribbon_width = other.ribbon_width.or(self.ribbon_width);
        self.ribbon_padding = other.ribbon_padding.or(self.ribbon_padding);
        self.profile_display = other.profile_display.or(self.profile_display);
        self.actions_display = other.actions_display.or(self.actions_display);
        self.profile_size = other.profile_size.or(self.profile_size);
        self.profile_weight = other.profile_weight.or(self.profile_weight);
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
        self.heading_spacing = other.heading_spacing.or(self.heading_spacing);
        self.paragraph_spacing = other.paragraph_spacing.or(self.paragraph_spacing);
        self.numbering = other.numbering.or(self.numbering);
        self.bullet_size = other.bullet_size.or(self.bullet_size);
        self.bullet_radius = other.bullet_radius.or(self.bullet_radius);
        self.bullet_pad = other.bullet_pad.or(self.bullet_pad);
        self.bullet_border = other.bullet_border.or(self.bullet_border);
        self.bullet_transform = other.bullet_transform.or(self.bullet_transform);
    }

    pub fn css(self, key: &str) -> Option<String> {
        if let Some(i) = FONT_WEIGHTS.iter().position(|k| *k == key) {
            return self.font_weights[i].map(|value| (f64::from(value) / 1000.).to_string());
        }
        if let Some(i) = HEADING_SIZES.iter().position(|k| *k == key) {
            return self.heading_sizes[i].map(Length::css);
        }
        if let Some(i) = HEADING_HEIGHTS.iter().position(|k| *k == key) {
            return self.heading_heights[i].map(LineHeight::css);
        }
        if let Some(i) = HEADING_WEIGHTS.iter().position(|k| *k == key) {
            return self.heading_weights[i].map(weight_css);
        }
        if let Some(i) = HEADING_STYLES.iter().position(|k| *k == key) {
            return self.heading_italics[i]
                .map(|italic| if italic { "italic" } else { "normal" }.into());
        }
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
            TITLE_SIZE => self.title_size.map(Length::css),
            TITLE_WEIGHT => self.title_weight.map(weight_css),
            TITLE_STYLE => self
                .title_italic
                .map(|v| if v { "italic" } else { "normal" }.into()),
            TITLE_HEIGHT => self.title_height.map(LineHeight::css),
            TITLE_MARGIN => self.title_margin.map(Length::css),
            LINE_HEIGHT => self.line_height.map(LineHeight::css),
            STACK_SHADOW => self.stack_shadow.map(Shadows::css),
            STACK_PANE => self.stack_pane.map(Length::css),
            STACK_WIDTH => self.stack_width.map(Length::css),
            STACK_SIZE => self.stack_size.map(Length::css),
            STACK_WEIGHT => self.stack_weight.map(weight_css),
            STACK_CASE => self.stack_case.map(|v| v.css().to_owned()),
            STACK_ALIGN => self.stack_align.map(|v| v.css().to_owned()),
            STACK_WRITING => self.stack_writing.map(|v| v.css().to_owned()),
            TAB_WIDTH => self.tab_width.map(Length::css),
            TAB_MAX_WIDTH => self.tab_max_width.map(Length::css),
            TAB_FONT_SIZE => self.tab_font_size.map(Length::css),
            LINK_WEIGHT => self.link_weight.map(weight_css),
            LINK_WIDTH => self.link_width.map(Length::css),
            MISSING_STYLE => self.missing_wavy.map(|w| {
                self.missing_pattern
                    .map(BorderStyle::css)
                    .unwrap_or(if w { "wavy" } else { "solid" })
                    .to_owned()
            }),
            MISSING_FILTER => self.missing_filter.as_ref().map(link_filter::Filters::css),
            MISSING_OPACITY => self
                .missing_opacity
                .map(|n| (f32::from(n) / 10000.).to_string()),
            QUOTE_BORDER => self.quote_border.map(Length::css),
            QUOTE_STYLE => self
                .quote_italic
                .map(|v| if v { "italic" } else { "normal" }.into()),
            STATUS_SIZE => self.status_size.map(Length::css),
            STATUS_POSITION => self.status_position.map(|v| v.css().to_owned()),
            STATUS_SCROLL => self.status_scroll.map(Length::css),
            STATUS_BORDER => self.status_border.map(padding_css),
            STATUS_RADIUS => self.status_radius.map(padding_css),
            TAB_CURVE => self.tab_curve.map(Length::css),
            TAB_RADIUS => self.tab_radius.map(Length::css),
            TAB_RADIUS_ACTIVE => self.tab_radius_active.map(Length::css),
            TAB_OUTLINE_WIDTH => self.tab_outline_width.map(Length::css),
            TAB_FONT_WEIGHT => self.tab_font_weight.map(weight_css),
            GRAPH_WIDTH => self.graph_width.map(Length::css),
            FILE_BORDER => self.file_border.map(Border::css),
            FILE_FOLD => self.file_fold.map(Length::css),
            FILE_MARGINS => self.file_margins.map(padding_css),
            FILE_WIDTH => self.file_width.map(FileWidth::css),
            TEXT_SIZE => self.text_size.map(Length::css),
            FILE_SIZE => self.file_size.map(Length::css),
            FILE_WEIGHT => self.file_weight.map(weight_css),
            FILE_JUSTIFY => self.file_justify.map(|v| v.css().to_owned()),
            SEARCH_ICON => self.search_icon.map(Length::css),
            SEARCH_CLEAR => self.search_clear.map(Length::css),
            SIDEBAR_TEXT => self.sidebar_text.map(UiDisplay::css),
            RIBBON_WIDTH => self.ribbon_width.map(Length::css),
            RIBBON_PADDING => self.ribbon_padding.map(padding_css),
            PROFILE_DISPLAY => self.profile_display.map(UiDisplay::css),
            ACTIONS_DISPLAY => self.actions_display.map(UiDisplay::css),
            PROFILE_SIZE => self.profile_size.map(Length::css),
            PROFILE_WEIGHT => self.profile_weight.map(weight_css),
            NAV_SIZE => self.nav_size.map(Length::css),
            NAV_GUIDE => self.nav_guide.map(Length::css),
            NAV_PADDING => self.nav_padding.map(Length::css),
            NAV_MARGIN => self.nav_margin.map(Length::css),
            INDENT => self.indent.map(Length::css),
            EDITING => self.editing_indent.map(Length::css),
            SOURCE => self.source_indent.map(Length::css),
            SPACING => self.spacing.map(Length::css),
            HEADING_SPACING => self.heading_spacing.map(Length::css),
            PARAGRAPH_SPACING => self.paragraph_spacing.map(Length::css),
            NUMBERED => self.numbering.map(|v| v.css().to_owned()),
            SIZE => self.size.map(Length::css),
            RADIUS => self.radius.map(Length::css),
            MARGIN => self.margin.map(Length::css),
            key if LINK_DECORATIONS.contains(&key) => {
                let i = LINK_DECORATIONS.iter().position(|k| *k == key)?;
                self.link_decorations[i].map(|enabled| {
                    if !enabled {
                        return "none".to_owned();
                    }
                    let mut css = "underline".to_owned();
                    if let Some(line) = self.link_lines[i] {
                        css.push(' ');
                        css.push_str(line.css());
                    }
                    if let Some(width) = self.link_widths[i] {
                        css.push(' ');
                        css.push_str(&width.css());
                    }
                    if let Some(color) = self.link_colors[i] {
                        css.push_str(&format!(" #{color:08x}"));
                    }
                    css
                })
            }
            DECORATION => self
                .strike
                .map(|b| if b { "line-through" } else { "none" }.to_owned()),
            _ => None,
        }
    }

    pub(super) fn set(&mut self, key: &str, value: &str, dark: bool) -> Result<(), &'static str> {
        if key == FILE_WIDTH {
            self.file_width = Some(FileWidth::parse(value.trim()).ok_or("unsupportedLength")?);
        } else if let Some(i) = FONT_WEIGHTS.iter().position(|k| *k == key) {
            self.font_weights[i] = Some(if key == "--bold-modifier" {
                let delta = calculation::number(value)
                    .filter(|n| (-1000.0..=1000.0).contains(n))
                    .ok_or("unsupportedBoldModifier")?;
                (delta * 1000.).round() as i32
            } else {
                weight(value).ok_or("unsupportedWeight")? as i32
            });
        } else if let Some(i) = HEADING_SIZES.iter().position(|k| *k == key) {
            let size = Length::parse(key, value.trim())
                .filter(|v| v.thousandths > 0)
                .ok_or("unsupportedLength")?;
            self.heading_sizes[i] = Some(size);
        } else if let Some(i) = HEADING_HEIGHTS.iter().position(|k| *k == key) {
            self.heading_heights[i] =
                Some(LineHeight::parse(value.trim()).ok_or("unsupportedLineHeight")?);
        } else if let Some(i) = HEADING_WEIGHTS.iter().position(|k| *k == key) {
            self.heading_weights[i] = Some(weight(value).ok_or("unsupportedWeight")?);
        } else if let Some(i) = HEADING_STYLES.iter().position(|k| *k == key) {
            self.heading_italics[i] = Some(italic(value)?);
        } else if key == TITLE_SIZE {
            self.title_size = Some(
                Length::parse(key, value.trim())
                    .filter(|v| v.thousandths > 0)
                    .ok_or("unsupportedLength")?,
            );
        } else if key == STACK_SHADOW {
            self.stack_shadow = Some(Shadows::parse(value, dark).ok_or("unsupportedStackShadow")?);
        } else if key == STACK_WRITING {
            self.stack_writing = Some(match value.trim().to_ascii_lowercase().as_str() {
                "vertical-rl" => StackWriting::VerticalRl,
                "vertical-lr" => StackWriting::VerticalLr,
                "sideways-rl" => StackWriting::SidewaysRl,
                "sideways-lr" => StackWriting::SidewaysLr,
                "horizontal-tb" => StackWriting::HorizontalTb,
                _ => return Err("unsupportedStackWritingMode"),
            });
        } else if key == STACK_ALIGN {
            self.stack_align = Some(match value.trim().to_ascii_lowercase().as_str() {
                "start" => StackAlign::Start,
                "left" => StackAlign::Left,
                "center" => StackAlign::Center,
                "end" => StackAlign::End,
                "right" => StackAlign::Right,
                _ => return Err("unsupportedStackAlign"),
            });
        } else if key == STACK_CASE {
            self.stack_case = Some(match value.trim().to_ascii_lowercase().as_str() {
                "none" => StackCase::None,
                "uppercase" => StackCase::Uppercase,
                "lowercase" => StackCase::Lowercase,
                _ => return Err("unsupportedTextTransform"),
            });
        } else if key == FILE_WEIGHT {
            self.file_weight = Some(weight(value).ok_or("unsupportedWeight")?);
        } else if key == FILE_JUSTIFY {
            self.file_justify = Some(match value.trim().to_ascii_lowercase().as_str() {
                "start" | "left" | "flex-start" => HeaderJustify::FlexStart,
                "center" => HeaderJustify::Center,
                "end" | "right" | "flex-end" => HeaderJustify::FlexEnd,
                "space-between" => HeaderJustify::SpaceBetween,
                "space-around" => HeaderJustify::SpaceAround,
                "space-evenly" => HeaderJustify::SpaceEvenly,
                _ => return Err("unsupportedAlignment"),
            });
        } else if key == TITLE_WEIGHT {
            self.title_weight = Some(weight(value).ok_or("unsupportedWeight")?);
        } else if key == QUOTE_STYLE {
            self.quote_italic = Some(italic(value)?);
        } else if key == TITLE_STYLE {
            self.title_italic = Some(italic(value)?);
        } else if key == TITLE_HEIGHT {
            self.title_height =
                Some(LineHeight::parse(value.trim()).ok_or("unsupportedLineHeight")?);
        } else if key == TITLE_MARGIN {
            self.title_margin = Some(Length::parse(key, value.trim()).ok_or("unsupportedLength")?);
        } else if key == LINE_HEIGHT {
            self.line_height =
                Some(LineHeight::parse(value.trim()).ok_or("unsupportedLineHeight")?);
        } else if key == STATUS_POSITION {
            self.status_position = Some(match value.trim().to_ascii_lowercase().as_str() {
                "static" => StatusPosition::Static,
                "relative" => StatusPosition::Relative,
                "absolute" => StatusPosition::Absolute,
                "fixed" => StatusPosition::Fixed,
                "sticky" => StatusPosition::Sticky,
                _ => return Err("unsupportedPosition"),
            });
        } else if key == FILE_BORDER {
            self.file_border =
                Some(Border::parse(key, value, dark).ok_or("unsupportedHeaderBorder")?);
        } else if key == FILE_MARGINS {
            self.file_margins = Some(item_padding(key, value).ok_or("unsupportedPadding")?);
        } else if key == STATUS_BORDER {
            self.status_border = Some(item_padding(key, value).ok_or("unsupportedBorderWidth")?);
        } else if key == STATUS_RADIUS {
            self.status_radius = Some(item_padding(key, value).ok_or("unsupportedRadius")?);
        } else if matches!(key, ITEM_PADDING | PARENT_PADDING | RIBBON_PADDING) {
            let parsed = item_padding(key, value).ok_or("unsupportedPadding")?;
            if key == RIBBON_PADDING {
                self.ribbon_padding = Some(parsed);
            } else if key == ITEM_PADDING {
                self.item_padding = Some(parsed);
            } else {
                self.parent_padding = Some(parsed);
            }
        } else if matches!(key, PROFILE_DISPLAY | ACTIONS_DISPLAY | SIDEBAR_TEXT) {
            let display = match value.trim().to_ascii_lowercase().as_str() {
                "none" => UiDisplay::None,
                "flex" => UiDisplay::Flex,
                "inline-flex" => UiDisplay::InlineFlex,
                "inline" => UiDisplay::Inline,
                "inline-block" => UiDisplay::InlineBlock,
                "block" => UiDisplay::Block,
                _ => return Err("unsupportedDisplay"),
            };
            if key == SIDEBAR_TEXT {
                self.sidebar_text = Some(display);
            } else if key == PROFILE_DISPLAY {
                self.profile_display = Some(display);
            } else {
                self.actions_display = Some(display);
            }
        } else if matches!(
            key,
            STACK_WEIGHT
                | TAB_FONT_WEIGHT
                | PROFILE_WEIGHT
                | ITEM_WEIGHT
                | ACTIVE_WEIGHT
                | HOVER_WEIGHT
                | HEADING
                | HEADING_HOVER
        ) {
            let parsed = weight(value).ok_or("unsupportedWeight")?;
            match key {
                STACK_WEIGHT => self.stack_weight = Some(parsed),
                TAB_FONT_WEIGHT => self.tab_font_weight = Some(parsed),
                PROFILE_WEIGHT => self.profile_weight = Some(parsed),
                HEADING => self.heading_weight = Some(parsed),
                HEADING_HOVER => self.heading_hover = Some(parsed),
                ACTIVE_WEIGHT => self.active_weight = Some(parsed),
                HOVER_WEIGHT => self.hover_weight = Some(parsed),
                _ => self.item_weight = Some(parsed),
            }
        } else if key == BULLET_BORDER {
            self.bullet_border =
                Some(Border::parse(key, value, dark).ok_or("unsupportedBulletBorder")?);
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
        } else if key == LINK_WEIGHT {
            self.link_weight = Some(weight(value).ok_or("unsupportedWeight")?);
        } else if key == MISSING_OPACITY {
            self.missing_opacity = Some(
                (calculation::opacity(value).ok_or("unsupportedOpacity")? * 10000.).round() as u16,
            );
        } else if key == MISSING_FILTER {
            self.missing_filter =
                Some(link_filter::Filters::parse(value).ok_or("unsupportedLinkFilter")?);
        } else if key == MISSING_STYLE {
            let (wavy, pattern) = match value.trim().to_ascii_lowercase().as_str() {
                "solid" => (false, None),
                "wavy" => (true, None),
                "dashed" => (false, Some(BorderStyle::Dashed)),
                "dotted" => (false, Some(BorderStyle::Dotted)),
                "double" => (false, Some(BorderStyle::Double)),
                _ => return Err("unsupportedLinkLine"),
            };
            self.missing_wavy = Some(wavy);
            self.missing_pattern = pattern;
        } else if let Some(i) = LINK_DECORATIONS.iter().position(|k| *k == key) {
            let declaration = value.trim().to_ascii_lowercase();
            let mut line = None;
            let mut width = None;
            let mut color = None;
            let mut underline = false;
            let mut pattern = false;
            if declaration != "none" {
                for part in expressions::fields(&declaration, false) {
                    match part {
                        "underline" if !underline => underline = true,
                        "solid" | "wavy" | "dotted" | "dashed" | "double" if !pattern => {
                            pattern = true;
                            line = match part {
                                "wavy" => Some(LinkLine::Wavy),
                                "dotted" => Some(LinkLine::Dotted),
                                "dashed" => Some(LinkLine::Dashed),
                                "double" => Some(LinkLine::Double),
                                _ => None,
                            };
                        }
                        _ => {
                            if width.is_none()
                                && let Some(len) = Length::parse(LINK_WIDTH, part)
                            {
                                width = Some(len);
                            } else if color.is_none() {
                                color = Some(if part == "currentcolor" {
                                    None
                                } else {
                                    Some(
                                        expressions::literal(part, dark)
                                            .ok_or("unsupportedLinkDecoration")?,
                                    )
                                });
                            } else {
                                return Err("unsupportedLinkDecoration");
                            }
                        }
                    }
                }
                if !underline {
                    return Err("unsupportedLinkDecoration");
                }
            }
            self.link_decorations[i] = Some(underline);
            self.link_lines[i] = line;
            self.link_widths[i] = width;
            self.link_colors[i] = color.flatten();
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
                STACK_PANE => self.stack_pane = Some(length),
                STACK_WIDTH => self.stack_width = Some(length),
                STACK_SIZE => self.stack_size = Some(length),
                TAB_WIDTH => self.tab_width = Some(length),
                TAB_MAX_WIDTH => self.tab_max_width = Some(length),
                TAB_FONT_SIZE => self.tab_font_size = Some(length),
                LINK_WIDTH => self.link_width = Some(length),
                QUOTE_BORDER => self.quote_border = Some(length),
                STATUS_SIZE => self.status_size = Some(length),
                STATUS_SCROLL => self.status_scroll = Some(length),
                TAB_CURVE => self.tab_curve = Some(length),
                TAB_RADIUS => self.tab_radius = Some(length),
                TAB_RADIUS_ACTIVE => self.tab_radius_active = Some(length),
                TAB_OUTLINE_WIDTH => self.tab_outline_width = Some(length),
                GRAPH_WIDTH => self.graph_width = Some(length),
                FILE_FOLD => self.file_fold = Some(length),
                TEXT_SIZE => self.text_size = Some(length),
                FILE_SIZE => self.file_size = Some(length),
                SEARCH_ICON => self.search_icon = Some(length),
                SEARCH_CLEAR => self.search_clear = Some(length),
                RIBBON_WIDTH => self.ribbon_width = Some(length),
                PROFILE_SIZE => self.profile_size = Some(length),
                NAV_SIZE => self.nav_size = Some(length),
                NAV_GUIDE => self.nav_guide = Some(length),
                NAV_PADDING => self.nav_padding = Some(length),
                NAV_MARGIN => self.nav_margin = Some(length),
                INDENT => self.indent = Some(length),
                EDITING => self.editing_indent = Some(length),
                SOURCE => self.source_indent = Some(length),
                SPACING => self.spacing = Some(length),
                HEADING_SPACING => self.heading_spacing = Some(length),
                PARAGRAPH_SPACING => self.paragraph_spacing = Some(length),
                SIZE => self.size = Some(length),
                RADIUS => self.radius = Some(length),
                MARGIN => self.margin = Some(length),
                _ => return Err("unsupportedLength"),
            }
        }
        Ok(())
    }
}
