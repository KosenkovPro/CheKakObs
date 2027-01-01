use super::*;

// A plain length retains the on-disk representation used by older profiles.
// Mixed units must be resolved against the target window before comparing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum FileWidth {
    Single(Length),
    Expression(Operation<Term>),
}

// Keep Copy and a fixed upper bound on the size of an imported expression.
// Untagged single terms retain the serialized representation of earlier themes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Term {
    Single(Length),
    Nested(Operation<Length>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Operation<T> {
    Min(T, T),
    Max(T, T),
    Min3(T, T, T),
    Max3(T, T, T),
    Clamp(T, T, T),
    Add(T, T),
    Sub(T, T),
}

fn sign(p: &mut Parser<'_>) -> Result<bool, Error> {
    p.expect_whitespace()?;
    let add = if p.try_parse(|r| r.expect_delim('+')).is_ok() {
        true
    } else {
        p.expect_delim('-')?;
        false
    };
    p.expect_whitespace()?;
    Ok(add)
}

fn length(p: &mut Parser<'_>) -> Result<Length, Error> {
    Length::next(FILE_WIDTH, p).ok_or_else(|| p.new_error_for_next_token())
}

impl<T: Copy + PartialEq> Operation<T> {
    fn parse<'i>(
        p: &mut Parser<'i>,
        term: impl Fn(&mut Parser<'i>, bool) -> Result<T, Error>,
    ) -> Result<Self, Error> {
        let Token::Function(name) = p.next()?.clone() else {
            return Err(p.new_error_for_next_token());
        };
        p.parse_nested_block(|q| {
            let calc = name.eq_ignore_ascii_case("calc");
            let first = term(q, !calc)?;
            if calc {
                let add = sign(q)?;
                let second = term(q, false)?;
                return Ok(if add {
                    Self::Add(first, second)
                } else {
                    Self::Sub(first, second)
                });
            }
            q.expect_comma()?;
            let second = term(q, true)?;
            match name.to_ascii_lowercase().as_str() {
                "min" | "max" => {
                    let min = name.eq_ignore_ascii_case("min");
                    if q.try_parse(|r| r.expect_comma()).is_ok() {
                        let third = term(q, true)?;
                        Ok(if min {
                            Self::Min3(first, second, third)
                        } else {
                            Self::Max3(first, second, third)
                        })
                    } else {
                        Ok(if min {
                            Self::Min(first, second)
                        } else {
                            Self::Max(first, second)
                        })
                    }
                }
                "clamp" => {
                    q.expect_comma()?;
                    Ok(Self::Clamp(first, second, term(q, true)?))
                }
                _ => Err(q.new_error_for_next_token()),
            }
        })
    }

    fn any(self, test: impl Fn(T) -> bool) -> bool {
        match self {
            Self::Clamp(a, b, c) | Self::Min3(a, b, c) | Self::Max3(a, b, c) => {
                test(a) || test(b) || test(c)
            }
            Self::Min(a, b) | Self::Max(a, b) | Self::Add(a, b) | Self::Sub(a, b) => {
                test(a) || test(b)
            }
        }
    }

    fn css(self, css: impl Fn(T) -> String) -> String {
        match self {
            Self::Min(a, b) => format!("min({}, {})", css(a), css(b)),
            Self::Max(a, b) => format!("max({}, {})", css(a), css(b)),
            Self::Min3(a, b, c) => format!("min({}, {}, {})", css(a), css(b), css(c)),
            Self::Max3(a, b, c) => format!("max({}, {}, {})", css(a), css(b), css(c)),
            Self::Clamp(a, b, c) => format!("clamp({}, {}, {})", css(a), css(b), css(c)),
            Self::Add(a, b) => format!("calc({} + {})", css(a), css(b)),
            Self::Sub(a, b) => format!("calc({} - {})", css(a), css(b)),
        }
    }

    fn resolve(self, px: impl Fn(T) -> Option<f32>) -> Option<f32> {
        Some(match self {
            Self::Min(a, b) => px(a)?.min(px(b)?),
            Self::Max(a, b) => px(a)?.max(px(b)?),
            Self::Min3(a, b, c) => px(a)?.min(px(b)?).min(px(c)?),
            Self::Max3(a, b, c) => px(a)?.max(px(b)?).max(px(c)?),
            Self::Clamp(a, b, c) => px(a)?.max(px(b)?.min(px(c)?)),
            Self::Add(a, b) => px(a)? + px(b)?,
            Self::Sub(a, b) => px(a)? - px(b)?,
        })
    }
}

impl Term {
    fn parse(p: &mut Parser<'_>, allow_sum: bool) -> Result<Self, Error> {
        if let Ok(first) = p.try_parse(length) {
            if allow_sum && let Ok(add) = p.try_parse(sign) {
                let second = length(p)?;
                return Ok(Self::Nested(if add {
                    Operation::Add(first, second)
                } else {
                    Operation::Sub(first, second)
                }));
            }
            return Ok(Self::Single(first));
        }
        Operation::parse(p, |q, _| length(q)).map(Self::Nested)
    }
    fn uses(self, unit: Unit) -> bool {
        match self {
            Self::Single(v) => v.unit == unit,
            Self::Nested(op) => op.any(|v| v.unit == unit),
        }
    }
    fn css(self) -> String {
        match self {
            Self::Single(v) => v.css(),
            Self::Nested(op) => op.css(Length::css),
        }
    }
}

impl FileWidth {
    pub(super) fn parse(text: &str) -> Option<Self> {
        if let Some(v) = Length::parse(FILE_WIDTH, text) {
            return Some(Self::Single(v));
        }
        let mut p = Parser::new(text);
        let op = Operation::parse(&mut p, Term::parse).ok()?;
        p.expect_exhausted().ok()?;
        // A single-unit result rejected by Length (zero, negative or too large)
        // must not bypass the ordinary file width limits.
        if let Operation::Add(Term::Single(a), Term::Single(b))
        | Operation::Sub(Term::Single(a), Term::Single(b)) = op
            && a.unit == b.unit
        {
            return None;
        }
        Some(Self::Expression(op))
    }
    pub(super) fn needs_pane(self) -> bool {
        matches!(self, Self::Expression(op) if op.any(|t|t.uses(Unit::Percent)))
    }
    pub(super) fn uses_zero(self) -> bool {
        match self {
            Self::Single(v) => v.unit == Unit::Ch,
            Self::Expression(op) => op.any(|t| t.uses(Unit::Ch)),
        }
    }
    pub(super) fn css(self) -> String {
        match self {
            Self::Single(v) => v.css(),
            Self::Expression(op) => op.css(Term::css),
        }
    }

    pub(super) fn resolve(
        self,
        font: u8,
        width: Option<f32>,
        height: Option<f32>,
        zero: Option<f32>,
        pane: Option<f32>,
    ) -> Option<u16> {
        let dimension = |v: Option<f32>| v.filter(|n| n.is_finite() && *n > 0.);
        let px = |v: Length| {
            let side = match v.unit {
                Unit::Vw => dimension(width)?,
                Unit::Vh => dimension(height)?,
                Unit::Vmin => dimension(width)?.min(dimension(height)?),
                Unit::Vmax => dimension(width)?.max(dimension(height)?),
                Unit::Ch => dimension(zero)?,
                Unit::Percent => dimension(pane)?,
                _ => 1.,
            };
            Some(v.pixels(f32::from(font), 16., side))
        };
        let result = match self {
            Self::Single(v) => px(v)?,
            Self::Expression(op) => op.resolve(|term| match term {
                Term::Single(v) => px(v),
                Term::Nested(inner) => inner.resolve(px),
            })?,
        };
        result
            .is_finite()
            .then(|| result.round().clamp(440., 1440.) as u16)
    }
}

#[test]
fn three_width_limits_resolve_in_the_active_pane() {
    for (css, expected) in [
        ("min(860px, 80ch, calc(100% - 2rem))", 668),
        ("max(540px, 80ch, 90%)", 720),
    ] {
        let w = FileWidth::parse(css).unwrap();
        assert!(w.uses_zero() && w.needs_pane());
        assert_eq!(FileWidth::parse(&w.css()), Some(w));
        assert_eq!(
            w.resolve(16, None, None, Some(9.), Some(700.)),
            Some(expected)
        );
    }
}
