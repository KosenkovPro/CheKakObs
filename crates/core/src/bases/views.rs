use super::{BTreeMap, Result, Row, Value, Vault, View};
use std::collections::BTreeSet;

#[derive(Debug, PartialEq)]
pub enum Presentation {
    Table,
    Cards {
        width: f32,
        aspect: f32,
        contain: bool,
    },
    List {
        marker: Marker,
        indent: bool,
        separator: String,
    },
}
#[derive(Debug, PartialEq)]
pub enum Marker {
    Bullet,
    Number,
    None,
}
#[derive(Debug, PartialEq)]
pub enum Cover {
    Color(u32),
    Image(String),
    Unavailable,
}

impl View {
    pub(super) fn presentation(&self) -> Result<Presentation> {
        match self.kind.as_str() {
            "table" => Ok(Presentation::Table),
            "cards" => {
                let width = self.card_size.unwrap_or(200.);
                let aspect = self.image_aspect_ratio.unwrap_or(1.);
                if !(60.0..=1200.).contains(&width) || !(0.1..=10.).contains(&aspect) {
                    return Err("Размер карточки вне диапазона".into());
                }
                let contain = match self.image_fit.as_str() {
                    "" | "cover" => false,
                    "contain" => true,
                    other => return Err(format!("Неизвестный режим обложки · {other}")),
                };
                Ok(Presentation::Cards {
                    width,
                    aspect,
                    contain,
                })
            }
            "list" => {
                let marker = match self.markers.as_str() {
                    "" | "bullet" | "bullets" => Marker::Bullet,
                    "number" | "numbers" | "numbered" => Marker::Number,
                    "none" => Marker::None,
                    other => return Err(format!("Неизвестный маркер · {other}")),
                };
                Ok(Presentation::List {
                    marker,
                    indent: self.indent_properties.unwrap_or(true),
                    separator: self.separator.clone().unwrap_or_else(|| ", ".into()),
                })
            }
            other => Err(format!("{} · не поддерживается вид {other}", self.name)),
        }
    }
}

impl Vault {
    pub(super) fn base_cover(&self, from: &str, v: Value) -> Option<Cover> {
        let raw = match &v {
            Value::Array(a) => a.first()?.as_str()?,
            _ => v.as_str()?,
        }
        .trim();
        if raw.is_empty() {
            return None;
        }
        if let Some(hex) = raw.strip_prefix('#')
            && hex.len() == 6
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(Cover::Color(u32::from_str_radix(hex, 16).ok()?));
        }
        let name = raw
            .strip_prefix("![[")
            .or_else(|| raw.strip_prefix("[["))
            .and_then(|s| s.strip_suffix("]]"))
            .unwrap_or(raw);
        if self.assets.contains(name) && super::super::pictures::is_image(name) {
            return Some(Cover::Image(name.to_owned()));
        }
        Some(
            self.picture_target(from, name)
                .and_then(|v| v.ok())
                .map(Cover::Image)
                .unwrap_or(Cover::Unavailable),
        )
    }
}

pub(super) fn rank_key(value: &Value) -> Result<String> {
    match value {
        Value::Array(_) | Value::Object(_) => Err("Ожидалось простое значение groupOrder".into()),
        Value::Number(n) => Ok(format!("n{}", n.as_f64().unwrap_or_default())),
        _ => Ok(value.to_string()),
    }
}
pub(super) fn ranks(view: &View) -> Result<Option<BTreeMap<String, usize>>> {
    let Some(order) = &view.group_order else {
        return Ok(None);
    };
    if view.group_by.is_none() {
        return Err("groupOrder требует groupBy".into());
    }
    let mut ranks = BTreeMap::new();
    for (i, key) in order.iter().enumerate() {
        if ranks.insert(rank_key(key)?, i).is_some() {
            return Err("Повтор значения groupOrder".into());
        }
    }
    Ok(Some(ranks))
}

fn compute(rows: &[Row], col: usize, name: &str) -> Result<String> {
    let cells = || rows.iter().map(|r| r.cells[col].as_str());
    let bool_count = |v| rows.iter().filter(|r| r.checks[col] == Some(v)).count();
    match name {
        "Empty" => return Ok(cells().filter(|s| s.is_empty()).count().to_string()),
        "Filled" => return Ok(cells().filter(|s| !s.is_empty()).count().to_string()),
        "Unique" => {
            return Ok(cells()
                .filter(|s| !s.is_empty())
                .collect::<BTreeSet<_>>()
                .len()
                .to_string());
        }
        "Checked" => return Ok(bool_count(true).to_string()),
        "Unchecked" => return Ok(bool_count(false).to_string()),
        "Earliest" | "Latest" => {
            let mut dates = cells()
                .filter(|s| !s.is_empty())
                .map(|s| {
                    s.parse::<jiff::civil::Date>()
                        .map_err(|_| "Ожидалась дата YYYY-MM-DD".to_owned())
                })
                .collect::<Result<Vec<_>>>()?;
            dates.sort_unstable();
            let date = if name == "Earliest" {
                dates.first()
            } else {
                dates.last()
            };
            return Ok(date.map(ToString::to_string).unwrap_or_default());
        }
        "Sum" | "Average" | "Min" | "Max" | "Median" | "Range" => (),
        _ => return Err(format!("Не поддерживается сводка · {name}")),
    }
    let mut nums = rows
        .iter()
        .filter_map(|r| r.numbers[col])
        .collect::<Vec<_>>();
    if nums.is_empty() && name != "Sum" {
        return Ok(String::new());
    }
    let min = || nums.iter().copied().fold(f64::INFINITY, f64::min);
    let max = || nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let result = match name {
        "Sum" => nums.iter().sum(),
        "Average" => nums.iter().sum::<f64>() / nums.len() as f64,
        "Min" => min(),
        "Max" => max(),
        "Range" => max() - min(),
        "Median" => {
            nums.sort_unstable_by(f64::total_cmp);
            let n = nums.len();
            nums[(n - 1) / 2].midpoint(nums[n / 2])
        }
        _ => unreachable!(),
    };
    if !result.is_finite() {
        return Err("Переполнение при расчёте сводки".into());
    }
    Ok(result.to_string())
}

pub(super) fn summaries(view: &View, rows: &[Row]) -> Result<BTreeMap<usize, Vec<String>>> {
    let mut output = BTreeMap::new();
    if view.summaries.is_empty() {
        return Ok(output);
    }
    for k in view.summaries.keys() {
        if !view.order.contains(k) {
            return Err(format!("Столбец сводки отсутствует · {k}"));
        }
    }
    let mut start = 0;
    loop {
        let mut end = start;
        while end < rows.len() && rows[start].same_group(&rows[end]) {
            end += 1
        }
        let mut cells = vec![String::new(); view.order.len()];
        for (i, key) in view.order.iter().enumerate() {
            if let Some(name) = view.summaries.get(key) {
                let value = compute(&rows[start..end], i, name)?;
                cells[i] = format!("{name} · {value}");
            }
        }
        output.insert(start, cells);
        if end == rows.len() {
            break;
        }
        start = end;
    }
    Ok(output)
}
