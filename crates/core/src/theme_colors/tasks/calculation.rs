//! Evaluate only expressions representable by a single stored unit.
//! Relative lengths are kept relative until GPUI knows the actual font size.
use super::{Error, Parser, Token, Unit};

// Angles participate in color arithmetic but are never stored as lengths.
#[derive(Clone, Copy, PartialEq)]
enum Dimension {
    Length(Unit),
    Degrees,
}

#[derive(Clone, Copy)]
struct Value {
    n: f64,
    unit: Option<Dimension>,
}

type Result<T> = std::result::Result<T, Error>;

impl Value {
    fn checked(self, p: &mut Parser<'_>) -> Result<Self> {
        if self.n.is_finite() && self.n.abs() <= 1e12 {
            Ok(self)
        } else {
            Err(p.new_error_for_next_token())
        }
    }
}

fn atom(p: &mut Parser<'_>, depth: u8, bindings: &[(&str, f64)]) -> Result<Value> {
    if depth > 16 {
        return Err(p.new_error_for_next_token());
    }
    let value = match p.next()?.clone() {
        Token::Ident(name) => Value {
            n: bindings
                .iter()
                .find(|(key, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, n)| *n)
                .ok_or_else(|| p.new_error_for_next_token())?,
            unit: None,
        },
        Token::Number { value, .. } => Value {
            n: value.into(),
            unit: None,
        },
        Token::Percentage {
            unit_value,
            int_value,
            ..
        } => {
            let percent = f64::from(unit_value) * 100.;
            Value {
                n: if int_value.is_some() {
                    percent.round()
                } else {
                    percent
                },
                unit: Some(Dimension::Length(Unit::Percent)),
            }
        }
        Token::Dimension { value, unit, .. } => {
            let n = f64::from(value);
            let (n, dimension) = match unit.to_ascii_lowercase().as_str() {
                "px" => (n, Dimension::Length(Unit::Px)),
                "em" => (n, Dimension::Length(Unit::Em)),
                "rem" => (n, Dimension::Length(Unit::Rem)),
                "ch" => (n, Dimension::Length(Unit::Ch)),
                "vw" => (n, Dimension::Length(Unit::Vw)),
                "vh" => (n, Dimension::Length(Unit::Vh)),
                "vmin" => (n, Dimension::Length(Unit::Vmin)),
                "vmax" => (n, Dimension::Length(Unit::Vmax)),
                "deg" => (n, Dimension::Degrees),
                "grad" => (n * 0.9, Dimension::Degrees),
                "turn" => (n * 360., Dimension::Degrees),
                "rad" => (n.to_degrees(), Dimension::Degrees),
                _ => return Err(p.new_error_for_next_token()),
            };
            Value {
                n,
                unit: Some(dimension),
            }
        }
        Token::ParenthesisBlock if depth > 0 => {
            p.parse_nested_block(|q| sum(q, depth + 1, bindings))?
        }
        Token::Function(name) => p.parse_nested_block(|q| {
            let first = sum(q, depth + 1, bindings)?;
            match name.to_ascii_lowercase().as_str() {
                "calc" => Ok(first),
                "min" | "max" => {
                    let min = name.eq_ignore_ascii_case("min");
                    let mut result = first;
                    while q.try_parse(|r| r.expect_comma()).is_ok() {
                        let item = sum(q, depth + 1, bindings)?;
                        if item.unit != result.unit {
                            return Err(q.new_error_for_next_token());
                        }
                        result.n = if min {
                            result.n.min(item.n)
                        } else {
                            result.n.max(item.n)
                        };
                    }
                    Ok(result)
                }
                "clamp" => {
                    q.expect_comma()?;
                    let preferred = sum(q, depth + 1, bindings)?;
                    q.expect_comma()?;
                    let upper = sum(q, depth + 1, bindings)?;
                    if preferred.unit != first.unit || upper.unit != first.unit {
                        return Err(q.new_error_for_next_token());
                    }
                    Ok(Value {
                        n: first.n.max(preferred.n.min(upper.n)),
                        ..first
                    })
                }
                _ => Err(q.new_error_for_next_token()),
            }
        })?,
        _ => return Err(p.new_error_for_next_token()),
    };
    value.checked(p)
}

fn product(p: &mut Parser<'_>, depth: u8, bindings: &[(&str, f64)]) -> Result<Value> {
    let mut left = atom(p, depth, bindings)?;
    loop {
        if p.try_parse(|q| q.expect_delim('*')).is_ok() {
            let right = atom(p, depth, bindings)?;
            if left.unit.is_some() && right.unit.is_some() {
                return Err(p.new_error_for_next_token());
            }
            left.unit = left.unit.or(right.unit);
            left.n *= right.n;
        } else if p.try_parse(|q| q.expect_delim('/')).is_ok() {
            let right = atom(p, depth, bindings)?;
            if right.unit.is_some() || right.n == 0. {
                return Err(p.new_error_for_next_token());
            }
            left.n /= right.n;
        } else {
            return Ok(left);
        }
        left.checked(p)?;
    }
}

fn sum(p: &mut Parser<'_>, depth: u8, bindings: &[(&str, f64)]) -> Result<Value> {
    let mut left = product(p, depth, bindings)?;
    // CSS requires whitespace on both sides of binary + and -.
    while let Ok(add) = p.try_parse(|q| -> Result<bool> {
        q.expect_whitespace()?;
        let add = if q.try_parse(|r| r.expect_delim('+')).is_ok() {
            true
        } else {
            q.expect_delim('-')?;
            false
        };
        q.expect_whitespace()?;
        Ok(add)
    }) {
        let right = product(p, depth, bindings)?;
        if right.unit != left.unit {
            return Err(p.new_error_for_next_token());
        }
        left.n += if add { right.n } else { -right.n };
        left.checked(p)?;
    }
    Ok(left)
}

pub(super) fn length(p: &mut Parser<'_>) -> Option<(f32, Unit)> {
    let value = atom(p, 0, &[]).ok()?;
    let unit = match value.unit {
        Some(Dimension::Length(unit)) => unit,
        None if value.n == 0. => Unit::Px,
        None | Some(Dimension::Degrees) => return None,
    };
    Some((value.n as f32, unit))
}

pub(in crate::theme_colors) fn opacity(text: &str) -> Option<f32> {
    ratio(text).filter(|n| *n <= 1.).map(|n| n as f32)
}

pub(super) fn ratio(text: &str) -> Option<f64> {
    let mut p = Parser::new(text);
    let value = atom(&mut p, 0, &[]).ok()?;
    p.expect_exhausted().ok()?;
    let n = match value.unit {
        None => value.n,
        Some(Dimension::Length(Unit::Percent)) => value.n / 100.,
        _ => return None,
    };
    (n >= 0.).then_some(n)
}

pub(super) fn number(text: &str) -> Option<f32> {
    let mut p = Parser::new(text);
    let value = atom(&mut p, 0, &[]).ok()?;
    p.expect_exhausted().ok()?;
    value.unit.is_none().then_some(value.n as f32)
}

pub(in crate::theme_colors) enum Component {
    Number(f64),
    Percent(f64),
    Degrees(f64),
}

pub(in crate::theme_colors) fn component(text: &str) -> Option<Component> {
    bound_component(text, &[])
}

pub(in crate::theme_colors) fn bound_component(
    text: &str,
    bindings: &[(&str, f64)],
) -> Option<Component> {
    let mut p = Parser::new(text);
    let value = atom(&mut p, 0, bindings).ok()?;
    p.expect_exhausted().ok()?;
    match value.unit {
        None => Some(Component::Number(value.n)),
        Some(Dimension::Degrees) => Some(Component::Degrees(value.n)),
        Some(Dimension::Length(Unit::Percent)) => Some(Component::Percent(value.n)),
        _ => None,
    }
}
