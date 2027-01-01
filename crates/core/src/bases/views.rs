use super::{
    BTreeMap, File, Result, Row, Value, Vault, View,
    expr::{Expr, Plan, Query},
};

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
    Remote(String),
    Unavailable,
}

impl View {
    pub(super) fn presentation(&self) -> Result<Presentation> {
        self.checked_presentation().map_err(|(_, message)| message)
    }

    pub(super) fn checked_presentation(
        &self,
    ) -> std::result::Result<Presentation, (&'static str, String)> {
        match self.kind.as_str() {
            "table" => Ok(Presentation::Table),
            "cards" | "kanban" => {
                let width =
                    self.card_size
                        .unwrap_or(if self.kind == "kanban" { 260. } else { 200. });
                let aspect = self.image_aspect_ratio.unwrap_or(1.);
                if !(60.0..=1200.).contains(&width) {
                    return Err((
                        "cardSize",
                        "Ширина карточки должна быть от 60 до 1200".into(),
                    ));
                }
                if !(0.1..=10.).contains(&aspect) {
                    return Err((
                        "imageAspectRatio",
                        "Соотношение сторон должно быть от 0,1 до 10".into(),
                    ));
                }
                let contain = match self.image_fit.as_str() {
                    "" | "cover" => false,
                    "contain" => true,
                    other => {
                        return Err(("imageFit", format!("Неизвестный режим обложки · {other}")));
                    }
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
                    other => return Err(("markers", format!("Неизвестный маркер · {other}"))),
                };
                Ok(Presentation::List {
                    marker,
                    indent: self.indent_properties.unwrap_or(true),
                    separator: self.separator.clone().unwrap_or_else(|| ", ".into()),
                })
            }
            other => Err((
                "type",
                format!("{} · не поддерживается вид {other}", self.name),
            )),
        }
    }
}

impl Vault {
    pub(super) fn base_cover(&self, from: &str, v: Value) -> Option<Cover> {
        let value = match &v {
            Value::Array(a) => a.first()?,
            other => other,
        };
        if let Some(source) = super::computed::image_source(value) {
            return Some(
                super::computed::local_image(value)
                    .map(|p| Cover::Image(p.into()))
                    .or_else(|| crate::web::address(source).ok().map(Cover::Remote))
                    .unwrap_or(Cover::Unavailable),
            );
        }
        let raw = super::computed::file_path(value)
            .or_else(|| super::computed::path(value))
            .or_else(|| super::computed::url(value))
            .or_else(|| value.as_str())?
            .trim();
        if raw.is_empty() {
            return None;
        }
        if let Ok(url) = crate::web::address(raw) {
            return Some(Cover::Remote(url));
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
    // Keep existing scalar and flat-list keys stable for saved fold state.
    // Match structured ordering by sorting object names, never rendered captions.
    fn append(key: &mut String, value: &Value, depth: usize) -> Result<()> {
        if depth > 32 {
            return Err("Слишком глубокая вложенность groupOrder".into());
        }
        match value {
            Value::Array(items) => {
                key.push('[');
                for item in items {
                    append(key, item, depth + 1)?;
                    key.push(',');
                }
                key.push(']');
            }
            Value::Object(_) => {
                if !super::expr::order::plain_object(value) {
                    return Err("Служебное значение формулы нельзя записать в groupOrder".into());
                }
                key.push('{');
                for (name, item) in super::expr::order::fields(value) {
                    key.push_str(&serde_json::to_string(name).map_err(crate::err)?);
                    key.push(':');
                    append(key, item, depth + 1)?;
                    key.push(',');
                }
                key.push('}');
            }
            Value::Number(n) => {
                let n = n.as_f64().unwrap_or_default();
                key.push_str(&format!("n{}", if n == 0. { 0. } else { n }));
            }
            _ => key.push_str(&value.to_string()),
        }
        Ok(())
    }
    let mut key = String::new();
    append(&mut key, value, 0)?;
    Ok(key)
}
pub(super) fn ranks(view: &View) -> Result<Option<BTreeMap<String, usize>>> {
    checked_ranks(view).map_err(|(_, message)| message)
}

type CheckedRanks = std::result::Result<Option<BTreeMap<String, usize>>, (Option<usize>, String)>;

pub(super) fn checked_ranks(view: &View) -> CheckedRanks {
    let Some(order) = &view.group_order else {
        return Ok(None);
    };
    if view.group_by.is_none() {
        return Err((None, "groupOrder требует groupBy".into()));
    }
    let mut ranks = BTreeMap::new();
    for (i, key) in order.iter().enumerate() {
        let key = rank_key(key).map_err(|message| (Some(i), message))?;
        if ranks.insert(key, i).is_some() {
            return Err((Some(i), "Повтор значения groupOrder".into()));
        }
    }
    Ok(Some(ranks))
}

fn compute(rows: &[Row], col: usize, name: &str) -> Result<String> {
    let empty_count = || rows.iter().filter(|r| r.scalars[col].is_empty()).count();
    let bool_count = |v| rows.iter().filter(|r| r.checks[col] == Some(v)).count();
    match name {
        "Empty" => return Ok(empty_count().to_string()),
        "Filled" => return Ok((rows.len() - empty_count()).to_string()),
        "Checked" => return Ok(bool_count(true).to_string()),
        "Unchecked" => return Ok(bool_count(false).to_string()),
        "Earliest" | "Latest" => {
            // Preserve the winning cell's precision. Use the original instant
            // for repeated local times when the clocks move back.
            let mut best: Option<(i64, &str)> = None;
            for row in rows {
                let cell = row.cells[col].as_str();
                if row.scalars[col].is_empty() {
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

// Neumaier summation keeps small contributions through cancellation.
// Scale only if intermediate overflow would hide a representable result.
fn total(nums: &[f64], average: bool) -> f64 {
    let accumulate = |scale: f64| {
        let (mut sum, mut correction) = (0.0_f64, 0.0);
        for &value in nums {
            let x = value / scale;
            let next = sum + x;
            correction += if sum.abs() >= x.abs() {
                (sum - next) + x
            } else {
                (x - next) + sum
            };
            sum = next;
        }
        sum + correction
    };
    let divisor = if average { nums.len() as f64 } else { 1.0 };
    let sum = accumulate(1.0);
    if sum.is_finite() {
        return sum / divisor;
    }
    let scale = nums.len().next_power_of_two() as f64;
    (accumulate(scale) / divisor) * scale
}

fn deviation(nums: &[f64]) -> f64 {
    // Normalize extreme magnitudes before computing population variance
    // so squaring a finite deviation cannot overflow or underflow.
    let largest = nums.iter().map(|x| x.abs()).fold(0.0, f64::max);
    if largest == 0.0 {
        return 0.0;
    }
    // A power of two preserves the spacing between adjacent large values.
    let scale = f64::from_bits(largest.to_bits() & f64::INFINITY.to_bits()).max(f64::MIN_POSITIVE);
    let origin = nums[0] / scale;
    let (mut mean, mut m2) = (0.0, 0.0);
    for (i, &value) in nums.iter().enumerate() {
        let x = value / scale - origin;
        let delta = x - mean;
        mean += delta / (i + 1) as f64;
        m2 += delta * (x - mean);
    }
    (m2 / nums.len() as f64).sqrt() * scale
}

pub(super) fn aggregate(mut nums: Vec<f64>, name: &str) -> Result<Option<f64>> {
    if nums.is_empty() && name != "Sum" {
        return Ok(None);
    }
    let min = || nums.iter().copied().fold(f64::INFINITY, f64::min);
    let max = || nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let result = match name {
        "Sum" => total(&nums, false),
        "Average" => total(&nums, true),
        "Min" => min(),
        "Max" => max(),
        "Range" => max() - min(),
        "Stddev" => deviation(&nums),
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
            } else if name != "Unique" {
                compute(&[], 0, name)?;
            }
        }
        for (i, k) in view.order.iter().enumerate() {
            if view
                .summaries
                .get(k)
                .is_some_and(|n| n == "Unique" || custom.contains_key(n))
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
        query: &Query<'_>,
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
                        query
                            .evaluator(base, context)
                            .summarize(expr, values)
                            .map_err(|e| format!("Сводка «{name}» · {key} · {e}"))?
                    } else if name == "Unique" {
                        let index = self
                            .columns
                            .binary_search(&i)
                            .map_err(|_| "Нет значений для сводки")?;
                        super::expr::order::distinct_count(
                            rows[start..end]
                                .iter()
                                .filter(|r| !r.scalars[i].is_empty())
                                .map(|r| &r.summary_values[index]),
                        )
                        .to_string()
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

#[cfg(test)]
mod tests {
    use super::aggregate;

    #[test]
    fn numeric_summaries_keep_finite_results() {
        let max = f64::MAX;
        assert_eq!(aggregate(vec![1e20, 1.0, -1e20], "Sum").unwrap(), Some(1.0));
        assert_eq!(aggregate(vec![max, max], "Average").unwrap(), Some(max));
        assert_eq!(aggregate(vec![max, max, -max], "Sum").unwrap(), Some(max));
        assert!(aggregate(vec![max, max], "Sum").is_err());
        for v in [1e-250, 1e250] {
            assert_eq!(aggregate(vec![-v, v], "Stddev").unwrap(), Some(v));
        }
    }
}
