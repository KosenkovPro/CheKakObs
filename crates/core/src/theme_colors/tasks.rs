use super::*;
use cssparser::Token;

pub const SIZE: &str = "--checkbox-size";
pub const RADIUS: &str = "--checkbox-radius";
pub const MARGIN: &str = "--checkbox-margin-inline-start";
pub const DECORATION: &str = "--checklist-done-decoration";
pub const TASK_KEYS: [&str; 4] = [SIZE, RADIUS, MARGIN, DECORATION];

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
            Token::Percentage { unit_value, .. } if key == RADIUS => {
                (*unit_value * 100., Unit::Percent)
            }
            _ => return None,
        };
        p.expect_exhausted().ok()?;
        if !amount.is_finite() || amount.abs() > 10000. || (key != MARGIN && amount < 0.) {
            return None;
        }
        let thousandths = (amount * 1000.).round() as i32;
        if key == SIZE && thousandths == 0 {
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TaskStyle {
    pub size: Option<Length>,
    pub radius: Option<Length>,
    pub margin: Option<Length>,
    pub strike: Option<bool>,
}

impl TaskStyle {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn count(&self) -> usize {
        [
            self.size.is_some(),
            self.radius.is_some(),
            self.margin.is_some(),
            self.strike.is_some(),
        ]
        .into_iter()
        .filter(|b| *b)
        .count()
    }

    pub fn merge(&mut self, other: Self) {
        self.size = other.size.or(self.size);
        self.radius = other.radius.or(self.radius);
        self.margin = other.margin.or(self.margin);
        self.strike = other.strike.or(self.strike);
    }

    pub fn css(self, key: &str) -> Option<String> {
        match key {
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
        if key == DECORATION {
            self.strike = Some(match value.trim().to_ascii_lowercase().as_str() {
                "line-through" => true,
                "none" => false,
                _ => return Err("unsupportedDecoration"),
            });
        } else {
            let length = Length::parse(key, value.trim()).ok_or("unsupportedLength")?;
            match key {
                SIZE => self.size = Some(length),
                RADIUS => self.radius = Some(length),
                MARGIN => self.margin = Some(length),
                _ => return Err("unsupportedLength"),
            }
        }
        Ok(())
    }
}
