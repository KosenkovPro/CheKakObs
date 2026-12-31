use super::*;
use unicode_segmentation::UnicodeSegmentation;

pub(super) const LARGE: &str = "Слишком большой результат формулы";
pub(super) const ITEMS: usize = 32768;

pub(super) struct Frame {
    pub value: Value,
    pub index: usize,
    pub acc: Option<Value>,
}

impl Eval<'_> {
    pub(super) fn transform(
        &mut self,
        input: Value,
        op: &str,
        args: &[Expr],
        depth: usize,
    ) -> Result<Value> {
        if input.is_null() {
            return Ok(Value::Null);
        }
        let Value::Array(items) = input else {
            return Err(format!("Ожидался список · {op}"));
        };
        if items.len() > ITEMS {
            return Err(LARGE.into());
        }
        let mut acc = if op == "reduce" {
            Some(self.eval(&args[2], depth)?)
        } else {
            None
        };
        let mut out = Vec::new();
        for (index, value) in items.into_iter().enumerate() {
            let outer = self.local.replace(Frame {
                value,
                index,
                acc: acc.take(),
            });
            let result = self.eval(&args[1], depth);
            let current = std::mem::replace(&mut self.local, outer).ok_or("Нет элемента списка")?;
            let result = result?;
            match op {
                "filter" if truth(&result) => out.push(current.value),
                "filter" => {}
                "reduce" => acc = Some(result),
                _ => out.push(result),
            }
        }
        Ok(acc.unwrap_or(Value::Array(out)))
    }

    pub(super) fn multiple(
        &mut self,
        first: Value,
        op: &str,
        rest: &[Expr],
        depth: usize,
    ) -> Result<Value> {
        let bad = || format!("Недопустимые аргументы · {op}");
        if first.is_null() {
            return Ok(Value::Null);
        }
        if matches!(op, "min" | "max") {
            let mut x = first.as_f64().ok_or_else(bad)?;
            for e in rest {
                let v = self.eval(e, depth)?;
                if v.is_null() {
                    return Ok(Value::Null);
                }
                let y = v.as_f64().ok_or_else(bad)?;
                x = if op == "min" { x.min(y) } else { x.max(y) };
            }
            return number(x);
        }
        if matches!(op, "containsAny" | "containsAll") {
            let all = op == "containsAll";
            for arg in rest {
                let v = self.eval(arg, depth)?;
                let found = match &first {
                    Value::String(s) => s.contains(computed::string_ref(&v).ok_or_else(bad)?),
                    Value::Array(a) => a.iter().any(|item| member(item, &v)),
                    _ => return Err(bad()),
                };
                if found != all {
                    return Ok((!all).into());
                }
            }
            return Ok(all.into());
        }
        let file = if op.starts_with("this.") {
            self.context.ok_or("Нет контекста базы")?
        } else {
            self.file
        };
        if op.ends_with(".hasLink") {
            if let Some(path) = computed::file_path(&first) {
                return Ok(file.has_link(path).into());
            }
            if let Some(path) = computed::path(&first) {
                return Ok(file
                    .has_link(&format!("{path}{}", computed::fragment(&first)))
                    .into());
            }
            if first.is_null() {
                return Ok(false.into());
            }
        }
        let name = first.as_str().ok_or_else(bad)?;
        if op.ends_with(".hasLink") {
            return Ok(file.has_link(name).into());
        }
        if op.ends_with(".hasProperty") {
            return Ok(file.props.contains_key(name).into());
        }
        if op.ends_with(".inFolder") {
            let f = name.trim_matches('/');
            let dir = file.folder;
            return Ok((f.is_empty()
                || dir == f
                || dir
                    .strip_prefix(f)
                    .is_some_and(|tail| tail.starts_with('/')))
            .into());
        }
        let has = |s: &str| {
            let needle = s.trim_start_matches('#').to_lowercase();
            file.tag_keys.iter().any(|tag| tags::matches(tag, &needle))
        };
        if has(name) {
            return Ok(true.into());
        }
        for e in rest {
            if has(self.eval(e, depth)?.as_str().ok_or_else(bad)?) {
                return Ok(true.into());
            }
        }
        Ok(false.into())
    }
}

pub(super) fn kind(v: &Value) -> &'static str {
    match v {
        Value::Array(_) => "list",
        Value::String(_) => "string",
        Value::Number(_) => "number",
        Value::Bool(_) => "boolean",
        Value::Object(_) if super::super::html::text(v).is_some() => "html",
        Value::Object(_) if computed::icon_name(v).is_some() => "icon",
        Value::Object(_) if computed::image_source(v).is_some() => "image",
        Value::Object(_) if computed::file_path(v).is_some() => "file",
        Value::Object(_) if computed::url(v).is_some() => "url",
        Value::Object(_) if computed::path(v).is_some() => "link",
        Value::Object(_) => temporal::kind(v).unwrap_or("object"),
        Value::Null => "null",
    }
}

pub(super) fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(text).collect::<Vec<_>>().join(", "),
        _ => computed::display(v)
            .map(str::to_owned)
            .or_else(|| temporal::display(v))
            .unwrap_or_else(|| v.to_string()),
    }
}

fn integer(v: &Value) -> Result<i64> {
    v.as_i64().ok_or("Нужен целочисленный аргумент".into())
}
pub(super) fn size(v: &Value) -> Result<usize> {
    usize::try_from(integer(v)?).map_err(|_| "Нужно неотрицательное число".into())
}
fn range(start: &Value, end: Option<&Value>, len: usize) -> Result<std::ops::Range<usize>> {
    let bound = |i: i64| {
        if i < 0 {
            len.saturating_sub(i.unsigned_abs() as usize)
        } else {
            len.min(i as usize)
        }
    };
    let start = bound(integer(start)?);
    let end = end.map(integer).transpose()?.map_or(len, bound);
    Ok(start..end.max(start))
}

pub(super) fn apply(
    op: &str,
    a: Value,
    b: Value,
    end: Option<Value>,
    budget: usize,
) -> Result<Value> {
    let bad = || format!("Недопустимые аргументы · {op}");
    let arg = || b.as_str().ok_or_else(bad);
    let check = |bytes: usize| if bytes > budget { Err(LARGE) } else { Ok(()) };
    if let Value::String(s) = a {
        return Ok(match op {
            "trim" => s.trim().into(),
            "reverse" => s.chars().rev().collect::<String>().into(),
            "title" => {
                let mut out = String::new();
                for part in s.split_word_bounds() {
                    let mut chars = part.chars();
                    if let Some(first) = chars.next() {
                        out.extend(first.to_uppercase())
                    }
                    out.push_str(chars.as_str());
                }
                out.into()
            }
            "repeat" => {
                let n = size(&b)?;
                check(s.len().saturating_mul(n))?;
                if s.is_empty() {
                    s.into()
                } else {
                    s.repeat(n).into()
                }
            }
            "replace" => {
                let from = arg()?;
                let to = end.as_ref().and_then(Value::as_str).ok_or_else(bad)?;
                let count = s.matches(from).count();
                check(
                    (s.len() - count * from.len()).saturating_add(count.saturating_mul(to.len())),
                )?;
                s.replace(from, to).into()
            }
            "split" => {
                let sep = arg()?;
                let limit = end.as_ref().map(size).transpose()?.unwrap_or(usize::MAX);
                let mut out = Vec::new();
                let mut bytes = 16;
                let mut add = |part: &str| -> Result<()> {
                    bytes += part.len() + 16;
                    check(bytes)?;
                    if out.len() >= ITEMS {
                        return Err(LARGE.into());
                    }
                    out.push(Value::from(part));
                    Ok(())
                };
                if sep.is_empty() {
                    for c in s.chars().take(limit) {
                        add(c.encode_utf8(&mut [0; 4]))?
                    }
                } else {
                    for part in s.split(sep).take(limit) {
                        add(part)?
                    }
                }
                Value::Array(out)
            }
            "slice" => {
                let r = range(&b, end.as_ref(), s.chars().count())?;
                s.chars()
                    .skip(r.start)
                    .take(r.len())
                    .collect::<String>()
                    .into()
            }
            "index" => s
                .chars()
                .nth(size(&b)?)
                .map(|c| Value::from(c.to_string()))
                .unwrap_or_default(),
            _ => return Err(bad()),
        });
    }
    let Value::Array(mut list) = a else {
        return Err(bad());
    };
    if list.len() > ITEMS {
        return Err(LARGE.into());
    }
    match op {
        "index" => return Ok(list.into_iter().nth(size(&b)?).unwrap_or_default()),
        "slice" => {
            let r = range(&b, end.as_ref(), list.len())?;
            list.truncate(r.end);
            list.drain(..r.start);
        }
        "join" => {
            let sep = arg()?;
            check(sep.len().saturating_mul(list.len().saturating_sub(1)))?;
            let mut out = String::new();
            for (i, v) in list.iter().enumerate() {
                let item = text(v);
                check(out.len() + item.len() + if i > 0 { sep.len() } else { 0 })?;
                if i > 0 {
                    out.push_str(sep)
                }
                out.push_str(&item)
            }
            return Ok(out.into());
        }
        "reverse" => list.reverse(),
        "flat" => {
            let mut flat = Vec::new();
            for item in list {
                match item {
                    Value::Array(a) => flat.extend(a),
                    _ => flat.push(item),
                }
                if flat.len() > ITEMS {
                    return Err(LARGE.into());
                }
            }
            list = flat;
        }
        "unique" => {
            let mut seen = BTreeSet::new();
            list.retain(|v| {
                // Match formula equality while retaining the first display caption.
                if let Some(path) = computed::path(v) {
                    return seen.insert(format!(
                        "link:{}:{path}{}",
                        path.len(),
                        computed::fragment(v)
                    ));
                }
                if let Some(address) = computed::url(v) {
                    return seen.insert(Value::from(address).to_string());
                }
                seen.insert(match v.as_f64() {
                    Some(0.) => "0".into(),
                    Some(x) => x.to_string(),
                    None => temporal::sort_key(v)
                        .map(|key| format!("{}:{key}", kind(v)))
                        .unwrap_or_else(|| v.to_string()),
                })
            });
        }
        "sort" => {
            if list.iter().all(Value::is_number) {
                list.sort_by(|a, b| {
                    a.as_f64()
                        .partial_cmp(&b.as_f64())
                        .unwrap_or(Ordering::Equal)
                });
            } else if list.first().is_some_and(|first| {
                list.iter()
                    .all(|v| kind(v) == kind(first) && temporal::sort_key(v).is_some())
            }) {
                list.sort_by(|a, b| {
                    temporal::sort_key(a)
                        .partial_cmp(&temporal::sort_key(b))
                        .unwrap_or(Ordering::Equal)
                });
            } else if list.iter().all(|v| computed::string_ref(v).is_some()) {
                list.sort_by(|a, b| computed::string_ref(a).cmp(&computed::string_ref(b)));
            } else if list.iter().all(|v| computed::path(v).is_some()) {
                list.sort_by(|a, b| {
                    computed::path(a)
                        .cmp(&computed::path(b))
                        .then_with(|| computed::fragment(a).cmp(computed::fragment(b)))
                });
            } else if list.iter().all(|v| computed::file_path(v).is_some()) {
                list.sort_by(|a, b| computed::file_path(a).cmp(&computed::file_path(b)));
            } else {
                return Err(bad());
            }
        }
        _ => return Err(bad()),
    }
    Ok(Value::Array(list))
}
