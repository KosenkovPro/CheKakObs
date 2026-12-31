use super::{
    BTreeMap, File, Result, Row, Value, Vault, View,
    expr::{Expr, Plan},
};
use std::collections::BTreeSet;

#[derive(Debug, PartialEq, Clone)]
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
#[derive(Debug, PartialEq, Clone)]
pub enum Marker {
    Bullet,
    Number,
    None,
}
#[derive(Debug, PartialEq, Clone)]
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
        let value = match &v {
            Value::Array(a) => a.first()?,
            other => other,
        };
        if super::computed::image_source(value).is_some() {
            return Some(
                super::computed::local_image(value)
                    .map(|p| Cover::Image(p.into()))
                    .unwrap_or(Cover::Unavailable),
            );
        }
        let raw = super::computed::file_path(value)
            .or_else(|| super::computed::path(value))
            .or_else(|| value.as_str())?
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
            // Preserve the winning cell's precision. Use the original instant
            // for repeated local times when the clocks move back.
            let mut best: Option<(i64, &str)> = None;
            for row in rows {
                let cell = row.cells[col].as_str();
                if cell.is_empty() {
                    continue;
                }
                let key = row.scalars[col]
                    .date(cell)
                    .ok_or_else(|| format!("Ожидалась дата или дата со временем · {}", row.path))?;
                if best.is_none_or(|(old, _)| {
                    if name == "Earliest" {
                        key < old
                    } else {
                        key > old
                    }
                }) {
                    best = Some((key, cell));
                }
            }
            return Ok(best.map(|(_, text)| text.to_owned()).unwrap_or_default());
        }
        "Sum" | "Average" | "Min" | "Max" | "Median" | "Range" | "Stddev" => (),
        _ => return Err(format!("Не поддерживается сводка · {name}")),
    }
    if name == "Range"
        && let Some(text) = super::scalar::temporal_range(rows, col)?
    {
        return Ok(text);
    }
    let nums = rows
        .iter()
        .filter_map(|r| r.scalars[col].number())
        .collect::<Vec<_>>();
    Ok(aggregate(nums, name)?
        .map(|x| x.to_string())
        .unwrap_or_default())
}

pub(super) fn aggregate(mut nums: Vec<f64>, name: &str) -> Result<Option<f64>> {
    if nums.is_empty() && name != "Sum" {
        return Ok(None);
    }
    let min = || nums.iter().copied().fold(f64::INFINITY, f64::min);
    let max = || nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let result = match name {
        "Sum" => nums.iter().sum(),
        "Average" => nums.iter().sum::<f64>() / nums.len() as f64,
        "Min" => min(),
        "Max" => max(),
        "Range" => max() - min(),
        "Stddev" => {
            // Population variance. Avoid subtracting the squares of large means.
            let (mut mean, mut m2) = (0.0, 0.0);
            for (i, &x) in nums.iter().enumerate() {
                let delta = x - mean;
                mean += delta / (i + 1) as f64;
                m2 += delta * (x - mean);
            }
            (m2 / nums.len() as f64).sqrt()
        }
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
    Ok(Some(result))
}

pub(super) struct Summaries {
    custom: BTreeMap<String, Expr>,
    columns: Vec<usize>,
}
impl Summaries {
    pub(super) fn compile(
        view: &View,
        defs: &BTreeMap<String, Value>,
        plan: &mut Plan,
    ) -> Result<Self> {
        let mut custom = BTreeMap::new();
        let mut columns = Vec::new();
        for (k, name) in &view.summaries {
            if !view.order.contains(k) {
                return Err(format!("Столбец сводки отсутствует · {k}"));
            }
            if let Some(def) = defs.get(name) {
                if !custom.contains_key(name) {
                    let source = def
                        .as_str()
                        .ok_or_else(|| format!("Ожидалась формула сводки · {name}"))?;
                    let expr = plan
                        .summary(source)
                        .map_err(|e| format!("Сводка «{name}» · {e}"))?;
                    custom.insert(name.clone(), expr);
                }
            } else {
                compute(&[], 0, name)?;
            }
        }
        for (i, k) in view.order.iter().enumerate() {
            if view
                .summaries
                .get(k)
                .is_some_and(|n| custom.contains_key(n))
            {
                columns.push(i)
            }
        }
        Ok(Self { custom, columns })
    }
    pub(super) fn needs_value(&self, index: usize) -> bool {
        self.columns.binary_search(&index).is_ok()
    }
    pub(super) fn render(
        &self,
        view: &View,
        rows: &mut [Row],
        plan: &Plan,
        base: &File<'_>,
        context: Option<&File<'_>>,
        cancelled: impl Fn() -> bool,
    ) -> Result<BTreeMap<usize, Vec<String>>> {
        let mut output = BTreeMap::new();
        if view.summaries.is_empty() {
            return Ok(output);
        }
        let mut bytes = 0;
        let mut start = 0;
        loop {
            let mut end = start;
            while end < rows.len() && rows[start].same_group(&rows[end]) {
                end += 1
            }
            let mut cells = vec![String::new(); view.order.len()];
            for (i, key) in view.order.iter().enumerate() {
                if let Some(name) = view.summaries.get(key) {
                    if cancelled() {
                        return Err("Расчёт сводки отменён".into());
                    }
                    let value = if let Some(expr) = self.custom.get(name) {
                        let index = self
                            .columns
                            .binary_search(&i)
                            .map_err(|_| "Нет значений для сводки")?;
                        let values = rows[start..end]
                            .iter_mut()
                            .map(|r| r.summary_values[index].take())
                            .collect();
                        plan.evaluator(base, context)
                            .summarize(expr, values)
                            .map_err(|e| format!("Сводка «{name}» · {key} · {e}"))?
                    } else {
                        compute(&rows[start..end], i, name)
                            .map_err(|e| format!("Сводка «{name}» · {key} · {e}"))?
                    };
                    bytes += name.len() + value.len() + 32;
                    if bytes > 32 * 1024 * 1024 {
                        return Err("Слишком большой результат сводок".into());
                    }
                    cells[i] = format!("{name} · {value}");
                }
            }
            output.insert(start, cells);
            if end == rows.len() {
                break;
            }
            start = end;
        }
        if !self.columns.is_empty() {
            for row in rows {
                row.summary_values = Box::default();
            }
        }
        Ok(output)
    }
}
