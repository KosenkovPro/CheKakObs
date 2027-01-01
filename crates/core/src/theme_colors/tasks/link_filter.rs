//! Color-only CSS filter functions for GPUI link runs. Work in unpremultiplied
//! sRGB and clamp after each primitive, in declaration order.
use super::{Parser, Token, bullet, calculation, raw};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Brightness,
    Contrast,
    Saturate,
    Hue,
    Invert,
    Grayscale,
    Sepia,
    Opacity,
}

impl Op {
    const NAMES: [(&'static str, Self); 8] = [
        ("brightness", Self::Brightness),
        ("contrast", Self::Contrast),
        ("saturate", Self::Saturate),
        ("hue-rotate", Self::Hue),
        ("invert", Self::Invert),
        ("grayscale", Self::Grayscale),
        ("sepia", Self::Sepia),
        ("opacity", Self::Opacity),
    ];

    fn amount(self, text: &str) -> Option<u32> {
        if self == Self::Hue {
            if text.is_empty() {
                return Some(0);
            }
            let angle = bullet::angle(&text.to_ascii_lowercase())?.to_degrees();
            if !angle.is_finite() {
                return None;
            }
            return Some((angle.rem_euclid(360.) * 1000.).round() as u32 % 360000);
        }
        let x = if text.is_empty() {
            1.
        } else {
            calculation::ratio(text)?
        };
        let x = match self {
            Self::Saturate | Self::Brightness | Self::Contrast if x > 1000. => return None,
            Self::Saturate | Self::Brightness | Self::Contrast => x,
            _ => x.min(1.),
        };
        Some((x * 10000.).round() as u32)
    }

    fn apply(self, amount: u32, [r, g, b, a]: [f32; 4]) -> [f32; 4] {
        let x = amount as f32 / 10000.;
        let rgb = [r, g, b];
        let mix = |other: [f32; 3]| std::array::from_fn(|i| rgb[i] + x * (other[i] - rgb[i]));
        let [red, green, blue] = match self {
            Self::Brightness => rgb.map(|c| c * x),
            Self::Contrast => rgb.map(|c| (c - 0.5) * x + 0.5),
            Self::Invert => mix(rgb.map(|c| 1. - c)),
            Self::Opacity => return [r, g, b, a * x],
            Self::Grayscale => mix([0.2126 * r + 0.7152 * g + 0.0722 * b; 3]),
            Self::Sepia => mix([
                0.393 * r + 0.769 * g + 0.189 * b,
                0.349 * r + 0.686 * g + 0.168 * b,
                0.272 * r + 0.534 * g + 0.131 * b,
            ]),
            Self::Saturate | Self::Hue => {
                let l = 0.213 * r + 0.715 * g + 0.072 * b;
                if self == Self::Saturate {
                    rgb.map(|c| l + x * (c - l))
                } else {
                    let (sin, cos) = (amount as f32 / 1000.).to_radians().sin_cos();
                    [
                        l + cos * (r - l) + sin * (b - l),
                        l + cos * (g - l) + sin * (0.143 * r + 0.140 * g - 0.283 * b),
                        l + cos * (b - l) + sin * (l - r),
                    ]
                }
            }
        };
        [red, green, blue, a].map(|c| c.clamp(0., 1.))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Filters([Option<(Op, u32)>; 8]);

impl Filters {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let mut result = Self::default();
        if text.trim().eq_ignore_ascii_case("none") {
            return Some(result);
        }
        let mut p = Parser::new(text);
        let mut slots = result.0.iter_mut();
        while !p.is_exhausted() {
            let Token::Function(name) = p.next().ok()? else {
                return None;
            };
            let op = Op::NAMES
                .iter()
                .find(|(key, _)| name.eq_ignore_ascii_case(key))?
                .1;
            let value = p.parse_nested_block(raw).ok()?;
            *slots.next()? = Some((op, op.amount(value)?));
        }
        result.active().then_some(result)
    }
    pub(super) fn active(&self) -> bool {
        self.0[0].is_some()
    }
    pub(super) fn css(&self) -> String {
        if !self.active() {
            return "none".into();
        }
        self.0
            .iter()
            .flatten()
            .map(|&(op, value)| {
                let key = Op::NAMES[op as usize].0;
                if op == Op::Hue {
                    format!("{key}({}deg)", f64::from(value) / 1000.)
                } else {
                    format!("{key}({})", f64::from(value) / 10000.)
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
    pub(super) fn apply(&self, color: [f32; 4]) -> [f32; 4] {
        self.0
            .iter()
            .flatten()
            .fold(color, |c, &(op, n)| op.apply(n, c))
    }
}

impl Serialize for Filters {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.css())
    }
}
impl<'de> Deserialize<'de> for Filters {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(d)?)
            .ok_or_else(|| serde::de::Error::custom("Invalid link filter"))
    }
}
