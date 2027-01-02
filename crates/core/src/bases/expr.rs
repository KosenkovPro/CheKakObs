//! Small, bounded interpreter shared by Bases filters and calculated columns.
//! Only values and explicit operations are available. Linked reads use the same watched inputs as rows.
mod collections;
mod linked;
mod numeric;
pub(super) mod order;
mod patterns;
use super::{BTreeMap, File, Result, Value, label, tags};
use super::{computed, temporal};
use std::{cmp::Ordering, collections::BTreeSet, sync::LazyLock};

#[derive(Debug)]
pub(super) enum Expr {
    Const(Value),
    Pattern(std::sync::Arc<patterns::Pattern>),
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
    pub(super) fn replacement_keys(token: &str) -> Vec<String> {
        if !token.starts_with('/') {
            return Vec::new();
        }
        patterns::Pattern::compile(token)
            .map(|pattern| pattern.replacement_keys())
            .unwrap_or_default()
    }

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
                // Keep physical line breaks and indentation in YAML block scalars.
                let dot = source[end..at].find('.').ok_or("Ожидалась точка")? + end;
                text.push_str(&source[cursor..dot]);
                text.push('[');
                text.push_str(&source[dot + 1..at]);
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
    pub(super) fn parse(source: &'a str) -> Result<Expr> {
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
        match (op, args.len()) {
            ("matches", 2)
            | ("file" | "asFile", 1)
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
            _ if t.starts_with('/') && t.len() > 1 => {
                Expr::Pattern(patterns::Pattern::compile(t)?.into())
            }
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
                } else if matches!(t, "formula" | "this") && self.eat("[") {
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
                let index = self.expression(0, depth + 1)?;
                self.expect("]")?;
                lhs = match (&lhs, &index) {
                    // Keep exact dependencies for literals, including note["file.name"].
                    (Expr::Key(k), Expr::Const(Value::String(field)))
                        if matches!(k.as_str(), "file" | "this.file" | "note" | "this.note") =>
                    {
                        Expr::Key(format!("{k}.{field}"))
                    }
                    (Expr::Key(k), _) if matches!(k.as_str(), "note" | "this.note") => {
                        let owner = if k == "note" {
                            "file.properties"
                        } else {
                            "this.file.properties"
                        };
                        Expr::Call("index".into(), vec![Expr::Key(owner.into()), index])
                    }
                    _ => Expr::Call("index".into(), vec![lhs, index]),
                };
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
            let Some(prec) = precedence(op) else { break };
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

pub(super) fn precedence(op: &str) -> Option<u8> {
    Some(match op {
        "||" => 1,
        "&&" => 2,
        "==" | "!=" => 3,
        "<" | "<=" | ">" | ">=" => 4,
        "+" | "-" => 5,
        "*" | "/" | "%" => 6,
        _ => return None,
    })
}

impl Expr {
    /// Enumerate literal property names without running selectors or resolving links.
    /// A partial result still includes known branches of nested conditionals.
    pub(super) fn property_keys(&self, visit: &mut impl FnMut(&str)) -> bool {
        match self {
            Self::Const(Value::String(name)) => {
                visit(name);
                true
            }
            Self::Call(op, args) if op == "if" => {
                let mut complete = args.len() == 3;
                for branch in args.iter().skip(1) {
                    complete &= branch.property_keys(visit);
                }
                complete
            }
            _ => false,
        }
    }

    pub fn filter(v: &Value, depth: usize) -> Result<Self> {
        if depth > 20 {
            return Err("Слишком глубокий фильтр".into());
        }
        match v {
            Value::Null if depth == 0 => Ok(Self::Const(true.into())),
            Value::String(s) => match Parser::parse(s)? {
                Expr::Pattern(_) => Err("В фильтре укажите вызов matches".into()),
                expr => Ok(expr),
            },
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Callback {
    MapOrFilter,
    Reduce,
}

#[derive(Default)]
pub(super) struct Plan {
    pub language: crate::UiLanguage,
    pub localized: bool,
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
    compiled: BTreeMap<String, std::sync::Arc<patterns::Pattern>>,
}
impl Plan {
    fn pattern(&self, value: &Value) -> Option<&patterns::Pattern> {
        // Values only select already compiled literals. Never compile data
        // read from the vault or a string produced during row evaluation.
        self.compiled
            .get(computed::regexp(value)?)
            .map(AsRef::as_ref)
    }

    fn can_be_pattern<'a>(&'a self, mut expr: &'a Expr) -> bool {
        for _ in 0..=self.formulas.len() {
            match expr {
                Expr::Pattern(_) => return true,
                Expr::Call(op, _) => return matches!(op.as_str(), "if" | "index" | "reduce"),
                Expr::Key(key) if matches!(key.as_str(), "value" | "acc") => return true,
                Expr::Key(key) => {
                    let Some(def) = self.formulas.get(key) else {
                        return false;
                    };
                    expr = def;
                }
                _ => return false,
            }
        }
        false
    }

    pub(super) fn with_language(language: crate::UiLanguage) -> Self {
        Self {
            language,
            ..Self::default()
        }
    }

    pub fn check(&mut self, e: &Expr, defs: &BTreeMap<String, Value>, depth: usize) -> Result<()> {
        self.check_in(e, defs, depth, None, false)
    }
    pub(super) fn summary(&mut self, source: &str) -> Result<Expr> {
        let expr = Parser::parse(source)?;
        self.check_in(&expr, &BTreeMap::new(), 0, None, true)?;
        Ok(expr)
    }
    fn check_in(
        &mut self,
        e: &Expr,
        defs: &BTreeMap<String, Value>,
        depth: usize,
        local: Option<Callback>,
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
                if let Some(frame) = local {
                    match k.as_str() {
                        "acc" if frame != Callback::Reduce => {
                            return Err("acc доступен только в reduce".into());
                        }
                        "acc" | "value" | "index" => return Ok(()),
                        _ => {}
                    }
                }
                if summary && !k.starts_with("this.") {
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
                self.localized |= matches!(op.as_str(), "relative" | "format");
                self.daily |= op == "today";
                self.randomized |= op == "random";
                self.tags |= op == "file.hasTag";
                self.links |= op == "file.hasLink";
                self.context_links |= op == "this.file.hasLink";
                self.fields |= op == "file.hasProperty";
                self.context |= op.starts_with("this.file.");
                self.context_tags |= op == "this.file.hasTag";
                self.context_fields |= op == "this.file.hasProperty";
                for (i, a) in args.iter().enumerate() {
                    // The initial value of reduce is evaluated before its own
                    // frame exists. Only the body shadows the enclosing frame.
                    let frame = match (op.as_str(), i) {
                        ("map" | "filter", 1) => Some(Callback::MapOrFilter),
                        ("reduce", 1) => Some(Callback::Reduce),
                        _ => local,
                    };
                    self.check_in(a, defs, depth + 1, frame, summary)?;
                    if op == "matches" && i == 0 && !self.can_be_pattern(a) {
                        return Err("Для matches требуется регулярное выражение".into());
                    }
                }
            }
            Expr::Pattern(pattern) => {
                self.patterns += 1;
                if self.patterns > 32 {
                    return Err("Слишком много регулярных выражений".into());
                }
                self.compiled
                    .entry(pattern.source.clone())
                    .or_insert_with(|| pattern.clone());
            }
            Expr::Const(_) => (),
        }
        Ok(())
    }
}

/// A single view shares its incoming-link lookup between filters, cells and summaries.
pub(super) struct Query<'a> {
    pub plan: &'a Plan,
    pub incoming: &'a dyn Fn(&str) -> Result<Value>,
}
impl Query<'_> {
    pub fn evaluator<'a>(&'a self, file: &'a File<'a>, context: Option<&'a File<'a>>) -> Eval<'a> {
        Eval {
            context,
            plan: self.plan,
            incoming: self.incoming,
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
    incoming: &'a dyn Fn(&str) -> Result<Value>,
    context: Option<&'a File<'a>>,
    plan: &'a Plan,
    file: &'a File<'a>,
    memo: BTreeMap<String, Value>,
    values: Option<Value>,
    local: Option<collections::Frame>,
    remaining: usize,
    pattern_work: usize,
}
pub(super) fn is_empty(v: &Value) -> bool {
    v.is_null()
        || v.as_str() == Some("")
        || super::html::text(v) == Some("")
        || v.as_object().is_some_and(|m| m.is_empty())
        || v.as_array().is_some_and(Vec::is_empty)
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
    if let (Value::Object(left), Value::Object(right)) = (a, b)
        && order::plain_object(a)
        && order::plain_object(b)
    {
        return left.len() == right.len()
            && left
                .iter()
                .all(|(name, value)| right.get(name).is_some_and(|other| equal(value, other)));
    }
    if let (Value::Array(left), Value::Array(right)) = (a, b) {
        return left.len() == right.len() && left.iter().zip(right).all(|(x, y)| equal(x, y));
    }
    if let (Some(raw), Some(address)) = (a.as_str(), computed::indexed_address(b)) {
        return raw == address;
    }
    if let (Some(address), Some(raw)) = (computed::indexed_address(a), b.as_str()) {
        return raw == address;
    }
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
        // Use the same allocation limit as backlinks reached through asFile().
        if matches!(k, "file.backlinks" | "this.file.backlinks") {
            let file = if k.starts_with("this.") {
                self.context.ok_or("Нет контекста базы")?
            } else {
                self.file
            };
            return (self.incoming)(file.path);
        }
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
            Expr::Pattern(pattern) => serde_json::json!({"$regexp": {"source": &pattern.source}}),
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
        // Avoid cloning the entire property map on each iteration of map/reduce.
        if matches!(op, "index" | "field" | "contains")
            && let [Expr::Key(owner), key] = args
            && matches!(owner.as_str(), "file.properties" | "this.file.properties")
        {
            let file = if owner == "file.properties" {
                self.file
            } else {
                self.context.ok_or("Нет контекста базы")?
            };
            let name = self.eval(key, depth)?;
            let name = name.as_str().ok_or("Имя свойства должно быть строкой")?;
            let value = file.props.get(name);
            return Ok(if op == "contains" {
                value.is_some().into()
            } else {
                value.cloned().unwrap_or_default()
            });
        }
        if matches!(op, "link" | "file.asLink" | "this.file.asLink") {
            let mut args = args.iter();
            let target = if op == "link" {
                let value = self.eval(args.next().ok_or("Нет адреса ссылки")?, depth)?;
                if value.is_null() {
                    return Ok(Value::Null);
                }
                Some(value)
            } else {
                None
            };
            let alias = args
                .next()
                .map(|arg| self.eval(arg, depth))
                .transpose()?
                .filter(|value| !value.is_null())
                .map(|value| collections::text(&value));
            let alias = alias.as_deref();
            if let Some(value) = target {
                if let Some(path) = computed::file_path(&value).or_else(|| computed::path(&value)) {
                    return computed::resolved(path, computed::fragment(&value), alias);
                }
                let raw =
                    computed::string_ref(&value).ok_or("link ожидает строку, файл или ссылку")?;
                return computed::make(self.file, Some(raw), alias);
            }
            let file = if op == "this.file.asLink" {
                self.context.ok_or("Нет контекста базы")?
            } else {
                self.file
            };
            return computed::make(file, None, alias);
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
                self.plan.language,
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
        // A web URL supports string methods, but it never denotes a vault
        // file. Reject file operations before losing its type to coercion.
        if computed::url(&a).is_some() && matches!(op, "file" | "asFile" | "linksTo") {
            return Err(format!("Для {op} нужна локальная ссылка или файл"));
        }
        let a = if matches!(op, "isType" | "list" | "image" | "==" | "!=")
            || (matches!(
                op,
                "file"
                    | "asFile"
                    | "linksTo"
                    | "field"
                    | "index"
                    | "file.hasLink"
                    | "this.file.hasLink"
            ) && computed::indexed_address(&a).is_some())
        {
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
            "toString" => {
                return Ok(temporal::formula_text(&a)
                    .unwrap_or_else(|| collections::text(&a))
                    .into());
            }
            "matches" => {
                return self
                    .plan
                    .pattern(&a)
                    .ok_or_else(bad)?
                    .matches(b, &mut self.pattern_work);
            }
            "replace" | "split" if computed::regexp(&b).is_some() => {
                let extra = args.get(2).map(|arg| self.eval(arg, depth)).transpose()?;
                return self.plan.pattern(&b).ok_or_else(bad)?.apply(
                    op,
                    a,
                    extra,
                    self.remaining,
                    &mut self.pattern_work,
                );
            }
            "isType" => return Ok((collections::kind(&a) == b.as_str().ok_or_else(bad)?).into()),
            "isTruthy" => return Ok(truth(&a).into()),
            "!" => return Ok((!truth(&a)).into()),
            "==" => return Ok(equal(&a, &b).into()),
            "!=" => return Ok((!equal(&a, &b)).into()),
            "isEmpty" => return Ok(is_empty(&a).into()),
            _ => (),
        };

        if a.is_null() || args.len() > 1 && b.is_null() {
            return Ok(Value::Null);
        }
        if computed::regexp(&a).is_some()
            || computed::image_source(&a).is_some()
            || computed::icon_name(&a).is_some()
            || super::html::text(&a).is_some()
        {
            return Err(bad());
        }
        let a = if op == "index" && b.is_number() {
            computed::string_value(a)
        } else {
            a
        };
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
            return temporal::apply(
                op,
                &a,
                &b,
                self.plan.clock.get_or_init(temporal::clock),
                self.plan.language,
            );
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
                    collections::size(&b)
                        .ok()
                        .filter(|&n| n <= 100)
                        .ok_or_else(bad)?
                };
                if op == "toFixed" {
                    return Ok(numeric::fixed(x, digits).into());
                }
                number(numeric::round(x, digits))
            }
            _ => Err(bad()),
        }
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn named_pattern_budget_counts_definitions_once() {
        let mut defs: BTreeMap<String, Value> = (0..33)
            .map(|i| (format!("p{i}"), Value::from("/a/")))
            .collect();
        defs.insert("alias".into(), "formula.p0".into());
        let mut plan = Plan::default();
        for i in 0..32 {
            plan.check(&Expr::Key(format!("formula.p{i}")), &defs, 0)
                .unwrap();
        }
        let call = Parser::parse("formula.alias.matches(file.name)").unwrap();
        plan.check(&call, &defs, 0).unwrap();
        assert_eq!(plan.patterns, 32);
        assert!(
            plan.check(&Expr::Key("formula.p32".into()), &defs, 0)
                .is_err()
        );
        for invalid in ["formula.alias", "note.pattern", "'/a/'"] {
            defs.insert("p0".into(), invalid.into());
            assert!(Plan::default().check(&call, &defs, 0).is_err());
        }
    }

    #[test]
    fn accumulator_scope_is_checked_before_reading_rows() {
        let check =
            |source: &str| Plan::default().check(&Parser::parse(source)?, &BTreeMap::new(), 0);
        for source in [
            "[].map(acc)",
            "[1].filter(if(false, acc, true))",
            "[1].reduce([2].map(acc)[0], 0)",
            "[1].map([2].reduce(acc + value, acc))",
        ] {
            assert!(check(source).unwrap_err().contains("acc"), "{source}");
        }
        check("[1].reduce([2].reduce(acc + value, acc), 0)").unwrap();
        check("[1].map(note.acc)").unwrap();
        check("[1].map([2].reduce(acc + value, value))").unwrap();
        assert!(Plan::default().summary("values.map(acc)").is_err());
        Plan::default()
            .summary("values.reduce(acc + value, 0)")
            .unwrap();
    }
}
