//! Small, bounded interpreter shared by Bases filters and calculated columns.
//! Only values and explicit operations are available. Linked reads use the same watched inputs as rows.
mod collections;
mod linked;
mod patterns;
use super::{BTreeMap, File, Result, Value, label, tags};
use super::{computed, temporal};
use std::{cmp::Ordering, collections::BTreeSet, sync::LazyLock};

#[derive(Debug)]
pub(super) enum Expr {
    Const(Value),
    Pattern(patterns::Pattern),
    Key(String),
    Call(String, Vec<Expr>),
}

pub(super) struct Parser<'a> {
    tokens: std::iter::Peekable<std::vec::IntoIter<&'a str>>,
    formula_tokens: Option<Vec<(&'a str, &'a str)>>,
}
pub(super) fn string(s: &str) -> Result<String> {
    if s.starts_with('"') {
        serde_json::from_str(s).map_err(|_| "Ошибка в строке".into())
    } else if s.starts_with('\'') {
        Ok(s[1..s.len() - 1].replace("\\'", "'").replace("\\\\", "\\"))
    } else {
        Err("Ожидалась строка".into())
    }
}
fn identifier(s: &str) -> bool {
    s.starts_with(|c: char| c.is_alphabetic() || c == '_')
}
impl<'a> Parser<'a> {
    pub(super) fn tokens(source: &'a str) -> Result<Vec<&'a str>> {
        static TOKEN: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(
            r#"^(?:[\p{L}_][\p{L}\p{M}\d_]*|[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?|"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|==|!=|>=|<=|&&|\|\||[-+*/%<>()!,.\[\]])"#
        ).unwrap()
        });
        if source.len() > 8192 {
            return Err("Слишком длинная формула".into());
        }
        let mut rest = source.trim();
        let mut tokens = Vec::new();
        while !rest.is_empty() {
            let token = if rest.starts_with('/') && patterns::operand(tokens.last().copied()) {
                patterns::literal(rest)?
            } else {
                TOKEN
                    .find(rest)
                    .ok_or_else(|| format!("Неизвестный синтаксис · {rest}"))?
                    .as_str()
            };
            tokens.push(token);
            if tokens.len() > 160 {
                return Err("Слишком сложная формула".into());
            }
            rest = rest[token.len()..].trim_start();
        }
        Ok(tokens)
    }
    pub(super) fn rename_formula(source: &'a str, old: &str, new: &str) -> Result<Option<String>> {
        let mut parser = Self {
            tokens: Self::tokens(source)?.into_iter().peekable(),
            formula_tokens: Some(Vec::new()),
        };
        parser.expression(0, 0)?;
        if parser.tokens.next().is_some() {
            return Err("Лишний символ в выражении".into());
        }
        let mut text = String::new();
        let mut cursor = 0;
        for (root, token) in parser.formula_tokens.unwrap_or_default() {
            let quoted = token.starts_with(['"', '\'']);
            let name = if quoted {
                string(token)?
            } else {
                token.to_owned()
            };
            if name == new {
                return Err(format!("Уже есть ссылка на formula.{new}"));
            }
            if name != old {
                continue;
            }
            // Both slices come from tokens of this source. Preserve whitespace
            // and the original notation when the new key is an identifier.
            let at = token.as_ptr() as usize - source.as_ptr() as usize;
            if quoted {
                text.push_str(&source[cursor..at]);
                text.push_str(&serde_json::to_string(new).map_err(super::err)?);
            } else if identifier(new) && Parser::tokens(new).is_ok_and(|v| v == [new]) {
                text.push_str(&source[cursor..at]);
                text.push_str(new);
            } else {
                let end = root.as_ptr() as usize - source.as_ptr() as usize + root.len();
                text.push_str(&source[cursor..end]);
                text.push('[');
                text.push_str(&serde_json::to_string(new).map_err(super::err)?);
                text.push(']');
            }
            cursor = at + token.len();
        }
        if cursor == 0 {
            return Ok(None);
        }
        text.push_str(&source[cursor..]);
        Parser::parse(&text)?;
        Ok(Some(text))
    }
    fn parse(source: &'a str) -> Result<Expr> {
        let tokens = Self::tokens(source)?;
        let mut parser = Self {
            tokens: tokens.into_iter().peekable(),
            formula_tokens: None,
        };
        let result = parser.expression(0, 0)?;
        if let Some(t) = parser.tokens.next() {
            return Err(format!("Лишний символ · {t}"));
        }
        Ok(result)
    }
    fn next(&mut self) -> Result<&'a str> {
        self.tokens.next().ok_or("Незавершённое выражение".into())
    }
    fn eat(&mut self, t: &str) -> bool {
        self.tokens.next_if_eq(&t).is_some()
    }
    fn expect(&mut self, t: &str) -> Result<()> {
        if self.eat(t) {
            Ok(())
        } else {
            Err(format!("Ожидалось {t}"))
        }
    }
    fn call(&mut self, op: &str, mut args: Vec<Expr>, depth: usize) -> Result<Expr> {
        if !self.eat(")") {
            loop {
                args.push(self.expression(0, depth + 1)?);
                if self.eat(")") {
                    break;
                }
                self.expect(",")?;
            }
        }
        // A file argument denotes its path only in a link predicate.
        if matches!(op, "file.hasLink" | "this.file.hasLink")
            && let [Expr::Key(key)] = args.as_mut_slice()
            && matches!(key.as_str(), "file" | "this.file")
        {
            key.push_str(".path");
        }
        match (op, args.len()) {
            ("matches", 2) if matches!(args.first(), Some(Expr::Pattern(_))) => {
                Ok(Expr::Call(op.into(), args))
            }
            ("file" | "asFile", 1)
            | ("asLink", 1 | 2)
            | ("linksTo" | "hasProperty" | "hasLink" | "inFolder", 2)
            | ("hasTag", 2..)
            | ("link", 1 | 2)
            | ("file.asLink" | "this.file.asLink", 0 | 1)
            | ("if", 2 | 3)
            | ("today" | "now" | "random", 0)
            | ("escapeHTML" | "keys" | "values" | "image" | "icon" | "html", 1)
            | ("date" | "number" | "duration" | "midnight" | "time" | "relative" | "isTruthy", 1)
            | ("format", 2)
            | ("file.hasTag" | "this.file.hasTag" | "min" | "max", 1..)
            | (
                "file.inFolder"
                | "this.file.inFolder"
                | "file.hasLink"
                | "this.file.hasLink"
                | "file.hasProperty"
                | "this.file.hasProperty",
                1,
            )
            | (
                "list" | "flat" | "reverse" | "sort" | "unique" | "trim" | "title" | "toString",
                1,
            )
            | ("map" | "filter" | "join" | "repeat" | "isType", 2)
            | ("reduce" | "replace", 3)
            | ("slice" | "split", 2 | 3)
            | ("containsAll" | "containsAny", 2..)
            | ("lower" | "upper" | "isEmpty" | "abs" | "ceil" | "floor", 1)
            | ("mean" | "sum" | "median" | "stddev" | "listMin" | "listMax", 1)
            | ("round", 1 | 2)
            | ("toFixed" | "contains" | "startsWith" | "endsWith", 2) => {
                Ok(Expr::Call(op.into(), args))
            }
            _ => Err(format!(
                "Не поддерживается функция или число аргументов · {op}"
            )),
        }
    }
    fn expression(&mut self, min: u8, depth: usize) -> Result<Expr> {
        if depth > 20 {
            return Err("Слишком глубокое выражение".into());
        }
        let t = self.next()?;
        let mut lhs = match t {
            _ if t.starts_with('/') && t.len() > 1 => Expr::Pattern(patterns::Pattern::compile(t)?),
            "[" => {
                let mut entries = vec![];
                if !self.eat("]") {
                    loop {
                        entries.push(self.expression(0, depth + 1)?);
                        if self.eat("]") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                Expr::Call("[]".into(), entries)
            }
            "(" => {
                let e = self.expression(0, depth + 1)?;
                self.expect(")")?;
                e
            }
            "!" | "-" => Expr::Call(
                if t == "!" { "!" } else { "neg" }.into(),
                vec![self.expression(7, depth + 1)?],
            ),
            "true" | "false" | "null" => Expr::Const(serde_json::from_str(t).unwrap()),
            _ if t.starts_with(['\'', '"']) => Expr::Const(string(t)?.into()),
            _ if t.starts_with(|c: char| c.is_ascii_digit()) => {
                Expr::Const(serde_json::from_str(t).map_err(|_| "Недопустимое число")?)
            }
            _ if identifier(t) => {
                if self.eat("(") {
                    if !matches!(
                        t,
                        "if" | "link"
                            | "file"
                            | "image"
                            | "icon"
                            | "html"
                            | "escapeHTML"
                            | "list"
                            | "min"
                            | "max"
                            | "date"
                            | "duration"
                            | "today"
                            | "now"
                            | "random"
                            | "number"
                    ) {
                        return Err(format!("Не поддерживается функция · {t}"));
                    }
                    self.call(t, vec![], depth)?
                } else if matches!(t, "file" | "note" | "formula" | "this") && self.eat("[") {
                    let token = self.next()?;
                    let k = string(token)?;
                    if t == "formula"
                        && let Some(refs) = &mut self.formula_tokens
                    {
                        refs.push((t, token));
                    }
                    self.expect("]")?;
                    Expr::Key(format!("{t}.{k}"))
                } else if matches!(t, "file" | "note" | "formula" | "this") && self.eat(".") {
                    let k = self.next()?;
                    if !identifier(k) {
                        return Err("Ожидалось имя свойства".into());
                    }
                    let key = format!("{t}.{k}");
                    if self.eat("(") {
                        self.call(&key, vec![], depth)?
                    } else {
                        if t == "formula"
                            && let Some(refs) = &mut self.formula_tokens
                        {
                            refs.push((t, k));
                        }
                        Expr::Key(key)
                    }
                } else {
                    Expr::Key(t.into())
                }
            }
            _ => return Err(format!("Неизвестное выражение · {t}")),
        };
        loop {
            if self.eat("[") {
                if let Expr::Key(k) = &lhs
                    && matches!(k.as_str(), "this.file" | "this.note")
                {
                    let field = string(self.next()?)?;
                    self.expect("]")?;
                    lhs = Expr::Key(format!("{k}.{field}"));
                    continue;
                }
                let index = self.expression(0, depth + 1)?;
                self.expect("]")?;
                lhs = Expr::Call("index".into(), vec![lhs, index]);
                continue;
            }
            if self.eat(".") {
                let method = self.next()?;
                lhs = if matches!(&lhs,Expr::Key(k) if k=="this.file" || k=="this.note")
                    && identifier(method)
                {
                    let Expr::Key(k) = lhs else { unreachable!() };
                    let key = format!("{k}.{method}");
                    if self.eat("(") {
                        self.call(&key, vec![], depth)?
                    } else {
                        Expr::Key(key)
                    }
                } else if matches!(
                    method,
                    "length"
                        | "year"
                        | "month"
                        | "day"
                        | "hour"
                        | "minute"
                        | "second"
                        | "millisecond"
                ) {
                    Expr::Call(method.into(), vec![lhs])
                } else if identifier(method) && self.tokens.peek().copied() != Some("(") {
                    Expr::Call("field".into(), vec![lhs, Expr::Const(Value::from(method))])
                } else {
                    self.expect("(")?;
                    if matches!(
                        method,
                        "if" | "link"
                            | "file"
                            | "image"
                            | "icon"
                            | "html"
                            | "escapeHTML"
                            | "list"
                            | "number"
                            | "duration"
                            | "today"
                            | "now"
                            | "random"
                            | "midnight"
                    ) {
                        return Err("Неизвестный метод".into());
                    }
                    self.call(
                        match method {
                            "date" => "midnight",
                            "min" => "listMin",
                            "max" => "listMax",
                            _ => method,
                        },
                        vec![lhs],
                        depth,
                    )?
                };
                continue;
            }
            let Some(&op) = self.tokens.peek() else { break };
            let prec = match op {
                "||" => 1,
                "&&" => 2,
                "==" | "!=" => 3,
                "<" | "<=" | ">" | ">=" => 4,
                "+" | "-" => 5,
                "*" | "/" | "%" => 6,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.tokens.next();
            let right = self.expression(prec + 1, depth + 1)?;
            lhs = Expr::Call(op.into(), vec![lhs, right]);
        }
        Ok(lhs)
    }
}

impl Expr {
    pub fn filter(v: &Value, depth: usize) -> Result<Self> {
        if depth > 20 {
            return Err("Слишком глубокий фильтр".into());
        }
        match v {
            Value::Null if depth == 0 => Ok(Self::Const(true.into())),
            Value::String(s) => Parser::parse(s),
            Value::Object(m) if m.len() == 1 => {
                let (op, values) = m.iter().next().unwrap();
                let args = values
                    .as_array()
                    .ok_or("Ожидался список фильтров")?
                    .iter()
                    .map(|v| Self::filter(v, depth + 1))
                    .collect::<Result<Vec<_>>>()?;
                let name = match op.as_str() {
                    "and" => "&&",
                    "or" => "||",
                    "not" if args.len() == 1 => "!",
                    _ => return Err(format!("Неизвестное условие · {op}")),
                };
                Ok(Self::Call(name.into(), args))
            }
            _ => Err("Не поддерживается структура фильтра".into()),
        }
    }
}

#[derive(Default)]
pub(super) struct Plan {
    formulas: BTreeMap<String, Expr>,
    visiting: BTreeSet<String>,
    pub context: bool,
    pub context_fields: bool,
    pub metadata: bool,
    pub context_metadata: bool,
    pub minute: bool,
    pub daily: bool,
    pub randomized: bool,
    pub clock: std::sync::OnceLock<jiff::Zoned>,
    pub context_tags: bool,
    pub backlinks: bool,
    pub links: bool,
    pub context_links: bool,
    pub fields: bool,
    pub tags: bool,
    linked: std::cell::RefCell<linked::Cache>,
    nodes: usize,
    patterns: usize,
}
impl Plan {
    pub fn check(&mut self, e: &Expr, defs: &BTreeMap<String, Value>, depth: usize) -> Result<()> {
        self.check_in(e, defs, depth, false, false)
    }
    pub(super) fn summary(&mut self, source: &str) -> Result<Expr> {
        let expr = Parser::parse(source)?;
        self.check_in(&expr, &BTreeMap::new(), 0, false, true)?;
        Ok(expr)
    }
    fn check_in(
        &mut self,
        e: &Expr,
        defs: &BTreeMap<String, Value>,
        depth: usize,
        local: bool,
        summary: bool,
    ) -> Result<()> {
        self.nodes += 1;
        if depth > 36 || self.nodes > 4096 {
            return Err("Слишком сложные зависимости формул".into());
        }
        match e {
            Expr::Key(k) => {
                if summary && k == "values" {
                    return Ok(());
                }
                if summary
                    && !k.starts_with("this.")
                    && !(local && matches!(k.as_str(), "value" | "index" | "acc"))
                {
                    return Err(format!("В сводке нет текущей строки · {k}"));
                }
                self.metadata |= matches!(k.as_str(), "file.size" | "file.ctime" | "file.mtime");
                self.context_metadata |= matches!(
                    k.as_str(),
                    "this.file.size" | "this.file.ctime" | "this.file.mtime"
                );
                self.fields |= k == "file.properties";
                self.context_fields |= k == "this.file.properties";
                self.tags |= k == "file.tags";
                self.backlinks |= matches!(k.as_str(), "file.backlinks" | "this.file.backlinks");
                self.links |= k == "file.links";
                self.context_links |= k == "this.file.links";
                self.context_tags |= k == "this.file.tags";
                if local && matches!(k.as_str(), "value" | "index" | "acc") {
                    return Ok(());
                }
                if let Some(name) = k.strip_prefix("formula.") {
                    if self.formulas.contains_key(k) {
                        return Ok(());
                    }
                    if !self.visiting.insert(k.clone()) {
                        return Err(format!("Циклическая зависимость · {k}"));
                    }
                    let source = defs
                        .get(name)
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("Не найдена формула · {name}"))?;
                    let expr = Parser::parse(source).map_err(|e| format!("{name} · {e}"))?;
                    self.check(&expr, defs, depth + 1)?;
                    self.visiting.remove(k);
                    self.formulas.insert(k.clone(), expr);
                } else if let Some(key) = k.strip_prefix("this.") {
                    if key.is_empty()
                        || key == "note"
                        || (key.starts_with("file.") && label(key) == key)
                    {
                        return Err(format!("Не поддерживается свойство · {k}"));
                    }
                    self.context = true;
                    self.context_fields |= key != "file" && !key.starts_with("file.");
                } else if k.is_empty() || (k.starts_with("file.") && label(k) == k) {
                    return Err(format!("Не поддерживается свойство · {k}"));
                } else if k != "file" && !k.starts_with("file.") {
                    self.fields = true
                }
            }
            Expr::Call(op, args) => {
                if summary && op.starts_with("file.") {
                    return Err(format!("В сводке нет текущего файла · {op}"));
                }
                self.minute |= matches!(op.as_str(), "now" | "relative");
                self.daily |= op == "today";
                self.randomized |= op == "random";
                if matches!(op.as_str(), "field" | "index")
                    && args.get(1).is_some_and(
                        |arg| matches!(arg, Expr::Const(Value::String(s)) if s == "backlinks"),
                    )
                {
                    self.backlinks = true;
                    self.linked.get_mut().need_incoming = true;
                }
                self.tags |= op == "file.hasTag";
                self.links |= op == "file.hasLink";
                self.context_links |= op == "this.file.hasLink";
                self.fields |= op == "file.hasProperty";
                self.context |= op.starts_with("this.file.");
                self.context_tags |= op == "this.file.hasTag";
                self.context_fields |= op == "this.file.hasProperty";
                for (i, a) in args.iter().enumerate() {
                    if matches!(a, Expr::Pattern(_))
                        && matches!((op.as_str(), i), ("matches", 0) | ("replace" | "split", 1))
                    {
                        self.patterns += 1;
                        if self.patterns > 32 {
                            return Err("Слишком много регулярных выражений".into());
                        }
                        continue;
                    }
                    let callback = i == 1 && matches!(op.as_str(), "map" | "filter" | "reduce");
                    self.check_in(a, defs, depth + 1, local || callback, summary)?
                }
            }
            Expr::Pattern(_) => {
                return Err("Регулярное выражение допустимо в matches, replace или split".into());
            }
            Expr::Const(_) => (),
        }
        Ok(())
    }
    pub fn evaluator<'a>(&'a self, file: &'a File<'a>, context: Option<&'a File<'a>>) -> Eval<'a> {
        Eval {
            context,
            plan: self,
            file,
            memo: BTreeMap::new(),
            values: None,
            local: None,
            remaining: 4 * 1024 * 1024,
            pattern_work: 32 * 1024 * 1024,
        }
    }
}
pub(super) struct Eval<'a> {
    context: Option<&'a File<'a>>,
    plan: &'a Plan,
    file: &'a File<'a>,
    memo: BTreeMap<String, Value>,
    values: Option<Value>,
    local: Option<collections::Frame>,
    remaining: usize,
    pattern_work: usize,
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Null => false,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
pub(super) fn number(x: f64) -> Result<Value> {
    if !x.is_finite() {
        return Err("Недопустимый числовой результат".into());
    }
    Ok(if x.fract() == 0. && x.abs() < 9_007_199_254_740_992. {
        (x as i64).into()
    } else {
        x.into()
    })
}
fn equal(a: &Value, b: &Value) -> bool {
    if computed::url(a).is_some() || computed::url(b).is_some() {
        return computed::string_ref(a) == computed::string_ref(b);
    }
    if let Some(path) = computed::path(a) {
        return computed::path(b) == Some(path) && computed::fragment(a) == computed::fragment(b);
    }
    if let Some(eq) = temporal::equal(a, b) {
        return eq;
    }
    if a.is_number() && b.is_number() {
        a.as_f64() == b.as_f64()
    } else {
        a == b
    }
}
// List membership can compare a computed link to the canonical addresses
// exposed by file.links and file.backlinks without using its display alias.
fn member(item: &Value, needle: &Value) -> bool {
    if let (Some(raw), Some(path)) = (item.as_str(), computed::path(needle)) {
        return raw.strip_prefix(path) == Some(computed::fragment(needle));
    }
    equal(item, needle)
}
pub(super) fn weight(v: &Value, depth: usize) -> Result<usize> {
    if depth > 32 {
        return Err("Слишком глубокий список в формуле".into());
    }
    match v {
        Value::Object(map) => map.iter().try_fold(64, |total, (key, value)| {
            Ok(total + key.len() + 32 + weight(value, depth + 1)?)
        }),
        Value::String(s) => Ok(s.len() + 16),
        Value::Array(a) => a
            .iter()
            .try_fold(16, |total, item| Ok(total + weight(item, depth + 1)?)),
        _ => Ok(16),
    }
}
impl Eval<'_> {
    pub fn test(&mut self, e: &Expr) -> Result<bool> {
        Ok(truth(&self.eval(e, 0)?))
    }
    pub fn column(&mut self, k: &str) -> Result<Value> {
        self.key(k, 0)
    }
    pub(super) fn summarize(mut self, expr: &Expr, values: Vec<Value>) -> Result<String> {
        if values.len() > collections::ITEMS {
            return Err("Слишком много строк для формулы сводки".into());
        }
        self.values = Some(Value::Array(values));
        let result = self.eval(expr, 0)?;
        Ok(if result.is_null() {
            String::new()
        } else {
            collections::text(&result)
        })
    }
    fn key(&mut self, k: &str, depth: usize) -> Result<Value> {
        if matches!(k, "file" | "this.file") {
            let file = if k == "file" {
                self.file
            } else {
                self.context.ok_or("Нет контекста базы")?
            };
            return Ok(linked::object(file.path));
        }
        if k == "values"
            && let Some(values) = &self.values
        {
            return Ok(values.clone());
        }
        if let Some(frame) = &self.local {
            match k {
                "value" => return Ok(frame.value.clone()),
                "index" => return Ok(frame.index.into()),
                "acc" => {
                    return frame
                        .acc
                        .clone()
                        .ok_or("acc доступен только в reduce".into());
                }
                _ => {}
            }
        }
        if let Some(expr) = self.plan.formulas.get(k) {
            if let Some(v) = self.memo.get(k) {
                return Ok(v.clone());
            }
            // Named formulas have their own scope and may be memoized across items.
            let outer = self.local.take();
            let result = self.eval(expr, depth + 1);
            self.local = outer;
            let v = result?;
            self.memo.insert(k.into(), v.clone());
            Ok(v)
        } else {
            if let Some(key) = k.strip_prefix("this.") {
                return Ok(self.context.ok_or("Нет контекста базы")?.value(key));
            }
            Ok(self.file.value(k))
        }
    }
    fn eval(&mut self, e: &Expr, depth: usize) -> Result<Value> {
        if depth > 48 {
            return Err("Слишком глубокая формула".into());
        }
        let v = match e {
            Expr::Key(k) => self.key(k, depth)?,
            Expr::Pattern(_) => return Err("Ожидался вызов метода регулярного выражения".into()),
            Expr::Const(v) => v.clone(),
            Expr::Call(op, args) => self.call(op, args, depth + 1)?,
        };
        self.remaining = self
            .remaining
            .checked_sub(weight(&v, 0)?)
            .ok_or("Слишком большой результат формулы")?;
        Ok(v)
    }
    fn call(&mut self, op: &str, args: &[Expr], depth: usize) -> Result<Value> {
        if let [Expr::Pattern(pattern), input] = args
            && op == "matches"
        {
            return pattern.matches(
                computed::string_value(self.eval(input, depth)?),
                &mut self.pattern_work,
            );
        }
        if let [input, Expr::Pattern(pattern), rest @ ..] = args
            && matches!(op, "replace" | "split")
        {
            let text = computed::string_value(self.eval(input, depth)?);
            let extra = rest.first().map(|arg| self.eval(arg, depth)).transpose()?;
            return pattern.apply(op, text, extra, self.remaining, &mut self.pattern_work);
        }
        if matches!(op, "link" | "file.asLink" | "this.file.asLink") {
            let mut values = Vec::new();
            for arg in args {
                match self.eval(arg, depth)? {
                    Value::String(s) => values.push(s),
                    Value::Null if op == "link" && values.is_empty() => return Ok(Value::Null),
                    Value::Null => values.push(String::new()),
                    value if !values.is_empty() || op != "link" => {
                        values.push(collections::text(&value))
                    }
                    value => values.push(
                        computed::file_path(&value)
                            .or_else(|| computed::url(&value))
                            .ok_or("link ожидает строку или файл")?
                            .to_owned(),
                    ),
                }
            }
            let file = if op == "this.file.asLink" {
                self.context.ok_or("Нет контекста базы")?
            } else {
                self.file
            };
            let mut values = values.iter().map(String::as_str);
            let raw = if op == "link" { values.next() } else { None };
            return computed::make(file, raw, values.next());
        }
        // Each call is independent. The existing per-row formula memo keeps
        // repeated reads of a named formula consistent across all consumers.
        if op == "random" {
            return number(fastrand::f64());
        }
        if matches!(op, "now" | "today") {
            return temporal::apply(
                op,
                &Value::Null,
                &Value::Null,
                self.plan.clock.get_or_init(temporal::clock),
            );
        }
        if op == "[]" {
            let items = args
                .iter()
                .map(|arg| self.eval(arg, depth))
                .collect::<Result<Vec<_>>>()?;
            return Ok(Value::Array(items));
        }
        if matches!(op, "&&" | "||") {
            let all = op == "&&";
            for arg in args {
                if truth(&self.eval(arg, depth)?) != all {
                    return Ok((!all).into());
                }
            }
            return Ok(all.into());
        }
        let a = self.eval(&args[0], depth)?;
        let a = if matches!(op, "isType" | "list" | "image" | "==" | "!=") {
            a
        } else {
            computed::string_value(a)
        };
        if op == "html" {
            return super::html::parse(&a);
        }
        if op == "icon" {
            return computed::icon(&a);
        }
        if op == "image" {
            return computed::image(self.file, &a);
        }
        if op == "if" {
            return match args.get(if truth(&a) { 1 } else { 2 }) {
                Some(branch) => self.eval(branch, depth),
                None => Ok(Value::Null),
            };
        }
        if matches!(
            op,
            "sum" | "mean" | "median" | "stddev" | "listMin" | "listMax"
        ) {
            if a.is_null() {
                return Ok(Value::Null);
            }
            let Value::Array(values) = a else {
                return Err(format!("Ожидался список · {op}"));
            };
            if matches!(op, "listMin" | "listMax")
                && let Some(value) = super::scalar::temporal_extreme(&values, op == "listMax")?
            {
                return Ok(value);
            }
            let nums = values.iter().filter_map(Value::as_f64).collect();
            return super::views::aggregate(
                nums,
                match op {
                    "mean" => "Average",
                    "sum" => "Sum",
                    "median" => "Median",
                    "stddev" => "Stddev",
                    "listMin" => "Min",
                    _ => "Max",
                },
            )?
            .map(number)
            .transpose()
            .map(|v| v.unwrap_or(Value::Null));
        }
        if matches!(
            op,
            "file"
                | "asFile"
                | "asLink"
                | "linksTo"
                | "hasLink"
                | "hasProperty"
                | "inFolder"
                | "hasTag"
        ) {
            return self.linked_call(a, op, &args[1..], depth);
        }
        if matches!(op, "filter" | "map" | "reduce") {
            return self.transform(a, op, args, depth);
        }
        if matches!(
            op,
            "min"
                | "max"
                | "containsAny"
                | "containsAll"
                | "file.hasTag"
                | "this.file.hasTag"
                | "file.inFolder"
                | "this.file.inFolder"
                | "file.hasLink"
                | "this.file.hasLink"
                | "file.hasProperty"
                | "this.file.hasProperty"
        ) {
            return self.multiple(a, op, &args[1..], depth);
        }
        let b = match args.get(1) {
            Some(x) if matches!(op, "==" | "!=" | "contains") => self.eval(x, depth)?,
            Some(x) => computed::string_value(self.eval(x, depth)?),
            None => Value::Null,
        };
        let bad = || format!("Недопустимые аргументы · {op}");
        match op {
            "list" => {
                return Ok(if a.is_array() {
                    a
                } else {
                    Value::Array(vec![a])
                });
            }
            "toString" => return Ok(collections::text(&a).into()),
            "isType" => return Ok((collections::kind(&a) == b.as_str().ok_or_else(bad)?).into()),
            "isTruthy" => return Ok(truth(&a).into()),
            "!" => return Ok((!truth(&a)).into()),
            "==" => return Ok(equal(&a, &b).into()),
            "!=" => return Ok((!equal(&a, &b)).into()),
            "isEmpty" => {
                return Ok((a.is_null()
                    || a.as_str() == Some("")
                    || super::html::text(&a) == Some("")
                    || a.as_object().is_some_and(|m| m.is_empty())
                    || a.as_array().is_some_and(Vec::is_empty))
                .into());
            }
            _ => (),
        };

        if a.is_null() || args.len() > 1 && b.is_null() {
            return Ok(Value::Null);
        }
        if computed::image_source(&a).is_some()
            || computed::icon_name(&a).is_some()
            || super::html::text(&a).is_some()
        {
            return Err(bad());
        }
        if let Some(path) = computed::file_path(&a) {
            if matches!(op, "field" | "index") {
                return self.linked_field(path, b.as_str().ok_or_else(bad)?);
            }
            return Err(bad());
        }
        if let Some(path) = computed::path(&a)
            && matches!(op, "field" | "index")
        {
            return Ok(match b.as_str() {
                Some("path") => path.into(),
                Some("display") => computed::display(&a).unwrap_or_default().into(),
                Some("fragment") => computed::fragment(&a).into(),
                _ => Value::Null,
            });
        }
        if a.is_object() && temporal::kind(&a).is_none() && computed::path(&a).is_none() {
            if matches!(op, "keys" | "values") {
                let fields = a.as_object().ok_or_else(bad)?;
                return Ok(Value::Array(if op == "keys" {
                    fields.keys().map(|key| Value::from(key.as_str())).collect()
                } else {
                    fields.values().cloned().collect()
                }));
            }
            if matches!(op, "field" | "index") {
                let key = b.as_str().ok_or_else(bad)?;
                return Ok(a.get(key).cloned().unwrap_or_default());
            }
            if op == "length" {
                return Ok(a.as_object().map_or(0, |m| m.len()).into());
            }
            if op == "contains" {
                return Ok(a.get(b.as_str().ok_or_else(bad)?).is_some().into());
            }
            if matches!(
                op,
                "year" | "month" | "day" | "hour" | "minute" | "second" | "millisecond"
            ) {
                return Ok(a.get(op).cloned().unwrap_or_default());
            }
        }
        if op == "field" {
            return Err(bad());
        }
        if matches!(
            op,
            "number"
                | "duration"
                | "date"
                | "time"
                | "relative"
                | "format"
                | "midnight"
                | "year"
                | "month"
                | "day"
                | "hour"
                | "minute"
                | "second"
                | "millisecond"
        ) || (matches!(op, "+" | "-" | "*" | "/" | "neg" | "<" | "<=" | ">" | ">=")
            && (a.is_object() || b.is_object()))
        {
            return temporal::apply(op, &a, &b, self.plan.clock.get_or_init(temporal::clock));
        }
        if matches!(
            op,
            "slice"
                | "split"
                | "replace"
                | "repeat"
                | "join"
                | "trim"
                | "title"
                | "sort"
                | "flat"
                | "unique"
                | "reverse"
                | "index"
        ) {
            let end = args.get(2).map(|arg| self.eval(arg, depth)).transpose()?;
            return collections::apply(op, a, b, end, self.remaining);
        }
        if matches!(op, "<" | ">" | "<=" | ">=") {
            let cmp = match (&a, &b) {
                (Value::String(x), Value::String(y)) => x.cmp(y),
                _ => a
                    .as_f64()
                    .and_then(|x| b.as_f64().and_then(|y| x.partial_cmp(&y)))
                    .ok_or_else(bad)?,
            };
            return Ok(match op {
                "<" => cmp == Ordering::Less,
                ">" => cmp == Ordering::Greater,
                "<=" => !cmp.is_gt(),
                _ => !cmp.is_lt(),
            }
            .into());
        }
        if op == "+" && (a.is_string() || b.is_string()) {
            return Ok((collections::text(&a) + &collections::text(&b)).into());
        }
        if let Some(s) = a.as_str() {
            let arg = || computed::string_ref(&b).ok_or_else(bad);
            return Ok(match op {
                "lower" => s.to_lowercase().into(),
                "escapeHTML" => s
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('"', "&quot;")
                    .replace('\'', "&#39;")
                    .into(),
                "upper" => s.to_uppercase().into(),
                "length" => s.chars().count().into(),
                "contains" => s.contains(arg()?).into(),
                "startsWith" => s.starts_with(arg()?).into(),
                "endsWith" => s.ends_with(arg()?).into(),
                _ => return Err(bad()),
            });
        }
        if let Some(list) = a.as_array() {
            return Ok(match op {
                "length" => list.len().into(),
                "contains" => list.iter().any(|x| member(x, &b)).into(),
                _ => return Err(bad()),
            });
        }
        let x = a.as_f64().ok_or_else(bad)?;
        let y = || b.as_f64().ok_or_else(bad);
        match op {
            "neg" => number(-x),
            "abs" => number(x.abs()),
            "ceil" => number(x.ceil()),
            "floor" => number(x.floor()),
            "+" => number(x + y()?),
            "-" => number(x - y()?),
            "*" => number(x * y()?),
            "/" => number(x / y()?),
            "%" => number(x % y()?),
            "round" | "toFixed" => {
                let digits = if args.len() == 1 {
                    0
                } else {
                    b.as_u64().filter(|n| *n <= 16).ok_or_else(bad)? as usize
                };
                if op == "toFixed" {
                    return Ok(format!("{x:.digits$}").into());
                }
                let scale = 10f64.powi(digits as i32);
                number((x * scale).round() / scale)
            }
            _ => Err(bad()),
        }
    }
}
