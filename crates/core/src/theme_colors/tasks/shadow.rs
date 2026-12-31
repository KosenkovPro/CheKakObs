use super::super::expressions;
use super::{Length, STACK_SHADOW, Unit};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Shadows([Option<Layer>; 3]);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    inset: bool,
    ink: Option<u32>,
    offsets: [Length; 4],
}

impl Shadows {
    pub(super) fn parse(text: &str, dark: bool) -> Option<Self> {
        let mut result = Self::default();
        let mut rest = text.trim();
        if rest.eq_ignore_ascii_case("none") {
            return Some(result);
        }
        for slot in &mut result.0 {
            let (layer, tail) =
                expressions::split(rest, ',').map_or((rest, None), |(a, b)| (a, Some(b)));
            *slot = Some(Layer::parse(layer, dark)?);
            let Some(tail) = tail else {
                return Some(result);
            };
            rest = tail;
        }
        None
    }

    pub(super) fn resolve(self, em: f32, ink: u32) -> impl Iterator<Item = (bool, u32, [f32; 4])> {
        self.0.into_iter().flatten().map(move |layer| {
            let mut px = layer
                .offsets
                .map(|v| v.pixels(em, 16., 0.).clamp(-64., 64.));
            px[2] = px[2].max(0.);
            (layer.inset, layer.ink.unwrap_or(ink), px)
        })
    }

    pub(super) fn css(self) -> String {
        let parts = self
            .0
            .into_iter()
            .flatten()
            .map(|layer| {
                let prefix = if layer.inset { "inset " } else { "" };
                let lengths = layer.offsets.map(Length::css).join(" ");
                let color = layer
                    .ink
                    .map_or_else(|| "currentColor".to_owned(), |ink| format!("#{ink:08x}"));
                format!("{prefix}{lengths} {color}")
            })
            .collect::<Vec<_>>();
        if parts.is_empty() {
            "none".into()
        } else {
            parts.join(", ")
        }
    }
}

impl Layer {
    fn parse(text: &str, dark: bool) -> Option<Self> {
        let mut offsets = [Length {
            thousandths: 0,
            unit: Unit::Px,
        }; 4];
        let mut count = 0;
        let mut inset = false;
        let mut color = None;
        let mut ended = false;
        let mut rest = text.trim();
        while !rest.is_empty() {
            // Keep nested color functions and their spaces together.
            let mut depth = 0usize;
            let mut end = rest.len();
            for (i, c) in rest.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => depth = depth.checked_sub(1)?,
                    c if c.is_ascii_whitespace() && depth == 0 => {
                        end = i;
                        break;
                    }
                    _ => {}
                }
            }
            if depth != 0 {
                return None;
            }
            let word = &rest[..end];
            rest = rest[end..].trim_start();
            if let Some(length) = Length::parse(STACK_SHADOW, word) {
                if ended || (count == 2 && length.thousandths < 0) {
                    return None;
                }
                *offsets.get_mut(count)? = length;
                count += 1;
            } else {
                ended |= count > 0;
                if word.eq_ignore_ascii_case("inset") && !inset {
                    inset = true;
                } else if color.is_none() {
                    color = Some(if word.eq_ignore_ascii_case("currentColor") {
                        None
                    } else {
                        Some(expressions::literal(word, dark)?)
                    });
                } else {
                    return None;
                }
            }
        }
        (count >= 2).then_some(Self {
            inset,
            ink: color.flatten(),
            offsets,
        })
    }
}

pub(super) fn serialize_css<S: serde::Serializer>(
    value: &Shadows,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.css())
}
