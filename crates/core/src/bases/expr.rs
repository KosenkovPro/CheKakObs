//! Small, bounded interpreter shared by Bases filters and calculated columns.
//! Only values and explicit operations are available. No I/O or extension hooks.
use super::{BTreeMap, File, Result, Value, label, tags};
use std::{cmp::Ordering, collections::BTreeSet, sync::LazyLock};

#[derive(Debug)]
pub(super) enum Expr {
    Const(Value),
    Key(String),
    Call(String, Vec<Expr>),
}

struct Parser<'a> {
    tokens: std::iter::Peekable<std::vec::IntoIter<&'a str>>,
}
fn string(s: &str) -> Result<String> {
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
    fn parse(source: &'a str) -> Result<Expr> {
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
            let token = TOKEN
                .find(rest)
                .ok_or_else(|| format!("Неизвестный синтаксис · {rest}"))?;
            tokens.push(token.as_str());
            if tokens.len() > 160 {
                return Err("Слишком сложная формула".into());
            }
            rest = rest[token.end()..].trim_start();
        }
        let mut parser = Self {
            tokens: tokens.into_iter().peekable(),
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
            ("if", 2 | 3)
            | ("file.hasTag" | "file.inFolder", 1)
            | ("lower" | "upper" | "isEmpty" | "abs" | "ceil" | "floor", 1)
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
                    if t != "if" {
                        return Err(format!("Не поддерживается функция · {t}"));
                    }
                    self.call(t, vec![], depth)?
                } else if matches!(t, "file" | "note" | "formula" | "this") && self.eat("[") {
                    let k = string(self.next()?)?;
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
                        Expr::Key(key)
                    }
                } else {
                    Expr::Key(t.into())
                }
            }
            _ => return Err(format!("Неизвестное выражение · {t}")),
        };
        loop {
            if self.eat(".") {
                let method = self.next()?;
                lhs = if matches!(&lhs,Expr::Key(k) if k=="this.file" || k=="this.note")
                    && identifier(method)
                {
                    let Expr::Key(k) = lhs else { unreachable!() };
                    Expr::Key(format!("{k}.{method}"))
                } else if method == "length" {
                    Expr::Call("length".into(), vec![lhs])
                } else {
                    self.expect("(")?;
                    if method == "if" {
                        return Err("Неизвестный метод".into());
                    }
                    self.call(method, vec![lhs], depth)?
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
    pub fields: bool,
    pub tags: bool,
    nodes: usize,
}
impl Plan {
    pub fn check(&mut self, e: &Expr, defs: &BTreeMap<String, Value>, depth: usize) -> Result<()> {
        self.nodes += 1;
        if depth > 36 || self.nodes > 4096 {
            return Err("Слишком сложные зависимости формул".into());
        }
        match e {
            Expr::Key(k) => {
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
                        || matches!(key, "file" | "note")
                        || (key.starts_with("file.") && label(key) == key)
                    {
                        return Err(format!("Не поддерживается свойство · {k}"));
                    }
                    self.context = true;
                    self.context_fields |= !key.starts_with("file.");
                } else if k.is_empty() || (k.starts_with("file.") && label(k) == k) {
                    return Err(format!("Не поддерживается свойство · {k}"));
                } else if !k.starts_with("file.") {
                    self.fields = true
                }
            }
            Expr::Call(op, args) => {
                self.tags |= op == "file.hasTag";
                for a in args {
                    self.check(a, defs, depth + 1)?
                }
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
            remaining: 4 * 1024 * 1024,
        }
    }
}
pub(super) struct Eval<'a> {
    context: Option<&'a File<'a>>,
    plan: &'a Plan,
    file: &'a File<'a>,
    memo: BTreeMap<String, Value>,
    remaining: usize,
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
fn number(x: f64) -> Result<Value> {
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
    if a.is_number() && b.is_number() {
        a.as_f64() == b.as_f64()
    } else {
        a == b
    }
}
fn weight(v: &Value) -> usize {
    match v {
        Value::String(s) => s.len() + 16,
        Value::Array(a) => a.iter().map(weight).sum::<usize>() + 16,
        _ => 16,
    }
}
impl Eval<'_> {
    pub fn test(&mut self, e: &Expr) -> Result<bool> {
        Ok(truth(&self.eval(e, 0)?))
    }
    pub fn column(&mut self, k: &str) -> Result<Value> {
        self.key(k, 0)
    }
    fn key(&mut self, k: &str, depth: usize) -> Result<Value> {
        if let Some(expr) = self.plan.formulas.get(k) {
            if let Some(v) = self.memo.get(k) {
                return Ok(v.clone());
            }
            let v = self.eval(expr, depth + 1)?;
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
            Expr::Const(v) => v.clone(),
            Expr::Call(op, args) => self.call(op, args, depth + 1)?,
        };
        self.remaining = self
            .remaining
            .checked_sub(weight(&v))
            .ok_or("Слишком большой результат формулы")?;
        Ok(v)
    }
    fn call(&mut self, op: &str, args: &[Expr], depth: usize) -> Result<Value> {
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
        if op == "if" {
            return match args.get(if truth(&a) { 1 } else { 2 }) {
                Some(branch) => self.eval(branch, depth),
                None => Ok(Value::Null),
            };
        }
        let b = match args.get(1) {
            Some(x) => self.eval(x, depth)?,
            None => Value::Null,
        };
        let bad = || format!("Недопустимые аргументы · {op}");
        match op {
            "!" => return Ok((!truth(&a)).into()),
            "==" => return Ok(equal(&a, &b).into()),
            "!=" => return Ok((!equal(&a, &b)).into()),
            "isEmpty" => {
                return Ok((a.is_null()
                    || a.as_str() == Some("")
                    || a.as_array().is_some_and(Vec::is_empty))
                .into());
            }
            _ => (),
        };

        if a.is_null() || args.len() > 1 && b.is_null() {
            return Ok(Value::Null);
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
            let text = |v: &Value| {
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string())
            };
            return Ok((text(&a) + &text(&b)).into());
        }
        if let Some(s) = a.as_str() {
            let arg = || b.as_str().ok_or_else(bad);
            return Ok(match op {
                "file.hasTag" => {
                    let t = s.trim_start_matches('#').to_lowercase();
                    self.file
                        .tags
                        .iter()
                        .any(|name| tags::matches(name, &t))
                        .into()
                }
                "file.inFolder" => {
                    let f = s.trim_matches('/');
                    let dir = self.file.folder;
                    (f.is_empty()
                        || dir == f
                        || dir
                            .strip_prefix(f)
                            .is_some_and(|tail| tail.starts_with('/')))
                    .into()
                }
                "lower" => s.to_lowercase().into(),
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
                "contains" => list.iter().any(|x| equal(x, &b)).into(),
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
