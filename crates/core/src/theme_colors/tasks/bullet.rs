use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BorderStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
    Double,
    Inset,
    Outset,
    Groove,
    Ridge,
}

impl BorderStyle {
    fn is_solid(&self) -> bool {
        *self == Self::Solid
    }

    pub fn css(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Dashed => "dashed",
            Self::Dotted => "dotted",
            Self::Double => "double",
            Self::Inset => "inset",
            Self::Outset => "outset",
            Self::Groove => "groove",
            Self::Ridge => "ridge",
        }
    }

    fn from_css(value: &str) -> Option<Self> {
        [
            Self::Solid,
            Self::Dashed,
            Self::Dotted,
            Self::Double,
            Self::Inset,
            Self::Outset,
            Self::Groove,
            Self::Ridge,
        ]
        .into_iter()
        .find(|style| value.eq_ignore_ascii_case(style.css()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Border {
    #[serde(default, skip_serializing_if = "BorderStyle::is_solid")]
    style: BorderStyle,
    width: Length,
    color: Option<u32>,
}

impl Border {
    pub(super) fn parse(key: &str, text: &str, dark: bool) -> Option<Self> {
        let text = text.trim();
        let zero = Length {
            thousandths: 0,
            unit: Unit::Px,
        };
        let (mut width, mut color, mut style) = (None, None, None);
        let mut hidden = false;
        let mut depth = 0usize;
        let mut start = 0;
        for (i, ch) in text.char_indices().chain([(text.len(), ' ')]) {
            match ch {
                '(' => depth += 1,
                ')' => depth = depth.checked_sub(1)?,
                _ if ch.is_ascii_whitespace() && depth == 0 => {
                    let part = &text[start..i];
                    start = i + 1;
                    if part.is_empty() {
                        continue;
                    }
                    if part.eq_ignore_ascii_case("none") || part.eq_ignore_ascii_case("hidden") {
                        if hidden || style.is_some() {
                            return None;
                        }
                        hidden = true;
                    } else if let Some(line) = BorderStyle::from_css(part) {
                        if hidden
                            || style.replace(line).is_some()
                            || (key == BULLET_BORDER && !line.is_solid())
                        {
                            return None;
                        }
                    } else if let Some(size) = match part.to_ascii_lowercase().as_str() {
                        "thin" => Some(Length {
                            thousandths: 1000,
                            unit: Unit::Px,
                        }),
                        "medium" => Some(Length {
                            thousandths: 3000,
                            unit: Unit::Px,
                        }),
                        "thick" => Some(Length {
                            thousandths: 5000,
                            unit: Unit::Px,
                        }),
                        _ => Length::parse(key, part),
                    } {
                        if width.replace(size).is_some() {
                            return None;
                        }
                    } else if color.is_none() {
                        color = Some(if part.eq_ignore_ascii_case("currentcolor") {
                            None
                        } else {
                            Some(expressions::literal(part, dark)?)
                        });
                    } else {
                        return None;
                    }
                }
                _ => {}
            }
        }
        if depth != 0 || text.is_empty() {
            return None;
        }
        if hidden
            || width.is_some_and(|v| v.thousandths == 0)
            || (style.is_none() && key == FILE_BORDER)
        {
            return Some(Self {
                style: BorderStyle::Solid,
                width: zero,
                color: None,
            });
        }
        Some(Self {
            style: style?,
            width: width.unwrap_or(Length {
                thousandths: 3000,
                unit: Unit::Px,
            }),
            color: color.flatten(),
        })
    }

    pub(super) fn css(self) -> String {
        if self.width.thousandths == 0 {
            return "none".into();
        }
        let color = self
            .color
            .map_or_else(|| "currentColor".to_owned(), |v| format!("#{v:08x}"));
        format!("{} {} {color}", self.width.css(), self.style.css())
    }
}

// Column vectors. Store the linear part and each translation unit separately
// so compositions remain relative to font and bullet size after a theme export.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Transform {
    linear: [i32; 4],
    shift: [[i32; 2]; 4],
}

const UNITS: [&str; 4] = ["px", "em", "rem", "%"];
const ONE: i32 = 1_000_000;
const IDENTITY: [i32; 4] = [ONE, 0, 0, ONE];

fn number(text: &str) -> Option<f64> {
    let value = text.trim().parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

pub(super) fn angle(text: &str) -> Option<f64> {
    let text = text.trim();
    for (unit, multiplier) in [
        ("deg", 1.),
        ("turn", 360.),
        ("grad", 0.9),
        ("rad", 180. / std::f64::consts::PI),
    ] {
        if let Some(n) = text.strip_suffix(unit) {
            return Some((number(n)? * multiplier).to_radians());
        }
    }
    (number(text)? == 0.).then_some(0.)
}

fn scale(text: &str) -> Option<f64> {
    if let Some(n) = text.strip_suffix('%') {
        Some(number(n)? / 100.)
    } else {
        number(text)
    }
}

impl Transform {
    pub(super) fn parse(text: &str) -> Option<Self> {
        let input = text.trim().to_ascii_lowercase();
        let mut rest = input.as_str();
        if rest.is_empty() || rest.len() > 1024 {
            return None;
        }
        if rest == "none" {
            rest = "";
        }
        let mut linear = [1., 0., 0., 1.];
        let mut shift = [[0.; 2]; 4];
        let mut count = 0;
        while !rest.is_empty() {
            count += 1;
            if count > 16 {
                return None;
            }
            let (name, body) = rest.split_once('(')?;
            let (args, tail) = body.split_once(')')?;
            rest = tail.trim_start();
            let args = args.split(',').map(str::trim).collect::<Vec<_>>();
            let [a, b, c, d] = linear;
            let mut add = |axis: usize, unit: usize, value: f64| {
                shift[unit][0] += value * linear[axis * 2];
                shift[unit][1] += value * linear[axis * 2 + 1];
            };
            let [e, f, g, h] = match (name, args.as_slice()) {
                ("rotate" | "rotatez", [v]) => {
                    let (s, c) = angle(v)?.sin_cos();
                    [c, s, -s, c]
                }
                ("scale", [v]) => {
                    let n = scale(v)?;
                    [n, 0., 0., n]
                }
                ("scale", [x, y]) => [scale(x)?, 0., 0., scale(y)?],
                ("scalex", [v]) => [scale(v)?, 0., 0., 1.],
                ("scaley", [v]) => [1., 0., 0., scale(v)?],
                ("skew", [x, y]) => [1., angle(y)?.tan(), angle(x)?.tan(), 1.],
                ("skew" | "skewx", [v]) => [1., 0., angle(v)?.tan(), 1.],
                ("skewy", [v]) => [1., angle(v)?.tan(), 0., 1.],
                ("matrix", [x, y, z, t, u, v]) => {
                    add(0, 0, number(u)?);
                    add(1, 0, number(v)?);
                    [number(x)?, number(y)?, number(z)?, number(t)?]
                }
                ("translate", [_, _]) | ("translate" | "translatex" | "translatey", [_]) => {
                    for (i, value) in args.iter().enumerate() {
                        let length = Length::parse(BULLET_TRANSFORM, value)?;
                        let unit = match length.unit {
                            Unit::Px => 0,
                            Unit::Em => 1,
                            Unit::Rem => 2,
                            Unit::Percent => 3,
                            Unit::Ch | Unit::Vw | Unit::Vh | Unit::Vmin | Unit::Vmax => {
                                return None;
                            }
                        };
                        add(
                            if name == "translatey" { 1 } else { i },
                            unit,
                            f64::from(length.thousandths) / 1000.,
                        );
                    }
                    continue;
                }
                _ => return None,
            };
            linear = [a * e + c * f, b * e + d * f, a * g + c * h, b * g + d * h];
            if linear.iter().any(|v| !v.is_finite() || v.abs() > 8.) {
                return None;
            }
        }
        if shift
            .iter()
            .flatten()
            .any(|v| !v.is_finite() || v.abs() > 10000.)
        {
            return None;
        }
        Some(Self {
            linear: linear.map(|v| (v * f64::from(ONE)).round() as i32),
            shift: shift.map(|pair| pair.map(|v| (v * 1000.).round() as i32)),
        })
    }

    pub(super) fn css(self) -> String {
        let mut result = Vec::new();
        for ([x, y], unit) in self.shift.into_iter().zip(UNITS) {
            if x != 0 || y != 0 {
                result.push(format!(
                    "translate({}{unit}, {}{unit})",
                    f64::from(x) / 1000.,
                    f64::from(y) / 1000.
                ));
            }
        }
        if self.linear != IDENTITY {
            let [a, b, c, d] = self.linear.map(|v| f64::from(v) / f64::from(ONE));
            result.push(format!("matrix({a}, {b}, {c}, {d}, 0, 0)"));
        }
        if result.is_empty() {
            "none".into()
        } else {
            result.join(" ")
        }
    }
}

impl TaskStyle {
    pub fn file_border_style(&self) -> Option<BorderStyle> {
        self.file_border
            .filter(|b| b.width.thousandths > 0)
            .map(|b| b.style)
    }

    pub fn file_header_border(&self) -> Option<(f32, Option<u32>)> {
        let em = self.file_header().0.unwrap_or(14.);
        self.file_border
            .map(|b| (b.width.pixels(em, 16., 0.).clamp(0., 8.), b.color))
    }

    pub fn bullet_border(&self, em: f32, side: f32) -> Option<(f32, Option<u32>)> {
        self.bullet_border
            .map(|b| (b.width.pixels(em, 16., side).clamp(0., side * 0.5), b.color))
    }

    pub fn bullet_matrix(&self, em: f32, side: f32) -> Option<[f32; 6]> {
        let t = self.bullet_transform?;
        let [a, b, c, d] = t.linear.map(|v| (v as f32 / ONE as f32).clamp(-8., 8.));
        let shift = |axis: usize| {
            t.shift
                .iter()
                .zip([1., em, 16., side / 100.])
                .map(|(pair, factor)| pair[axis] as f32 * factor / 1000.)
                .sum::<f32>()
                .clamp(-em, em)
        };
        Some([a, b, c, d, shift(0), shift(1)])
    }
}
