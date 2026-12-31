use super::context::Pattern;

type Parsed<T> = std::result::Result<T, &'static str>;
const EXPECTED: &str = "Ожидается слово, фраза или группа";
const COMPLEX: &str = "Слишком сложный запрос";
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Path,
    File,
    Content,
    Line,
    Block,
    Section,
    Task(Option<bool>),
    Tag,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Text,
    Key,
    Value,
    Scalar,
}

use super::temporal::Calendar;

pub(super) enum Expr {
    All(Vec<Expr>),
    Any(Vec<Expr>),
    Not(Box<Expr>),
    Wiki {
        target: String,
        embed: bool,
        case: bool,
    },
    Pattern {
        re: Pattern,
        literal: Option<String>,
        case: bool,
    },
    In(Scope, Box<Expr>),
    Field(Box<Expr>, Option<Box<Expr>>),
    Null,
    Compare(&'static str, f64),
    Calendar(&'static str, Calendar, String),
    Exists,
}
impl Expr {
    pub fn parse(query: &str, case: bool) -> Parsed<Self> {
        Self::parse_located(query, case).map_err(|(message, _)| message)
    }

    pub(super) fn parse_located(
        query: &str,
        case: bool,
    ) -> Result<Self, (&'static str, std::ops::Range<usize>)> {
        if query.len() > 4096 {
            return Err((COMPLEX, query.floor_char_boundary(4096)..query.len()));
        }
        let mut p = Parser {
            rest: query,
            nodes: 0,
            marked: query.len(),
        };
        let expr = p.or(Mode::Text, case, 0).map_err(|message| {
            let start = query.len() - p.marked;
            let end = query.len() - p.rest.len();
            (message, start..end)
        })?;
        if !p.rest.is_empty() {
            let start = query.len() - p.rest.len();
            return Err(("Лишняя закрывающая скобка", start..start + 1));
        }
        Ok(expr)
    }
    // Only positive literals required by every valid match can reject files.
    pub fn necessary(&self) -> Option<&str> {
        match self {
            Self::All(items) => items
                .iter()
                .filter_map(Self::necessary)
                .max_by_key(|s| s.len()),
            Self::Pattern { literal, .. } => {
                literal.as_deref().filter(|s| !s.contains(['\n', '\r']))
            }
            Self::In(
                Scope::Line | Scope::Block | Scope::Task(_) | Scope::Content | Scope::Section,
                e,
            ) => e.necessary(),
            _ => None,
        }
    }
    pub fn includes_files(&self) -> bool {
        match self {
            Self::In(Scope::File | Scope::Path, _) => true,
            Self::All(v) | Self::Any(v) => v.iter().any(Self::includes_files),
            Self::Not(e) => e.includes_files(),
            _ => false,
        }
    }
    pub fn path_only(&self) -> bool {
        match self {
            Self::In(Scope::File | Scope::Path, _) => true,
            Self::All(v) | Self::Any(v) => v.iter().all(Self::path_only),
            Self::Not(e) => e.path_only(),
            _ => false,
        }
    }
}

struct Parser<'a> {
    rest: &'a str,
    nodes: usize,
    // Bytes remaining at the start of the active term, including nested groups.
    marked: usize,
}
impl Parser<'_> {
    fn space(&mut self) {
        self.rest = self.rest.trim_start()
    }
    fn eat(&mut self, s: &str) -> bool {
        if let Some(tail) = self.rest.strip_prefix(s) {
            self.rest = tail;
            true
        } else {
            false
        }
    }
    fn is_or(&self) -> bool {
        self.rest.strip_prefix("OR").is_some_and(|s| {
            s.is_empty() || s.starts_with(char::is_whitespace) || s.starts_with(['(', ')', ']'])
        })
    }
    fn or(&mut self, mode: Mode, case: bool, depth: usize) -> Parsed<Expr> {
        let mut items = vec![self.and(mode, case, depth)?];
        while self.is_or() {
            self.eat("OR");
            items.push(self.and(mode, case, depth)?);
        }
        Ok(if items.len() == 1 {
            items.pop().unwrap()
        } else {
            Expr::Any(items)
        })
    }
    fn and(&mut self, mode: Mode, case: bool, depth: usize) -> Parsed<Expr> {
        let mut items = vec![];
        loop {
            self.space();
            if self.rest.is_empty()
                || self.rest.starts_with(')')
                || self.is_or()
                || (matches!(mode, Mode::Key | Mode::Value) && self.rest.starts_with(']'))
                || (mode == Mode::Key && self.rest.starts_with(':'))
            {
                break;
            }
            items.push(self.atom(mode, case, depth)?);
        }
        match items.len() {
            0 => {
                self.marked = self.rest.len();
                Err(EXPECTED)
            }
            1 => Ok(items.pop().unwrap()),
            _ => Ok(Expr::All(items)),
        }
    }
    fn atom(&mut self, mode: Mode, case: bool, depth: usize) -> Parsed<Expr> {
        self.space();
        let opening = self.rest.len();
        self.marked = opening;
        self.nodes += 1;
        if depth >= 24 || self.nodes > 96 {
            return Err(COMPLEX);
        }
        if self.rest.is_empty() || self.rest.starts_with(')') || self.is_or() {
            return Err(EXPECTED);
        }
        if self.eat("(") {
            let group = self.or(mode, case, depth + 1)?;
            if !self.eat(")") {
                self.marked = opening;
                return Err("Не закрыта группа (…)");
            }
            return Ok(group);
        }
        if !(mode == Mode::Value
            && self.rest.starts_with('-')
            && self.rest[1..].starts_with(|c: char| c.is_ascii_digit()))
            && self.eat("-")
        {
            return Ok(Expr::Not(Box::new(self.atom(mode, case, depth + 1)?)));
        }
        // A pasted wiki link is a single search term, including spaces in
        // its filename. A single opening bracket still starts a property.
        if matches!(mode, Mode::Text | Mode::Value)
            && (self.rest.starts_with("[[") || self.rest.starts_with("![["))
        {
            let embed = self.rest.starts_with('!');
            let rest = &self.rest[2 + usize::from(embed)..];
            let Some((inner, tail)) = rest.split_once("]]") else {
                self.rest = "";
                return Err("Не закрыта ссылка [[…]]");
            };
            self.rest = tail;
            if inner.contains(['[', ']', '\n', '\r'])
                || crate::references::address(inner).trim().is_empty()
            {
                return Err("Укажите адрес внутри [[…]]");
            }
            let target = crate::references::logical(inner);
            return Ok(Expr::Wiki {
                target,
                embed,
                case,
            });
        }
        if mode == Mode::Text && self.eat("[") {
            let key = self.or(Mode::Key, case, depth + 1)?;
            let value = if self.eat(":") {
                Some(Box::new(self.or(Mode::Value, case, depth + 1)?))
            } else {
                None
            };
            if !self.eat("]") {
                self.marked = opening;
                return Err("Не закрыто условие свойства […]");
            }
            return Ok(Expr::Field(Box::new(key), value));
        }
        if self.eat("match-case:") {
            return self.atom(mode, true, depth + 1);
        }
        if self.eat("ignore-case:") {
            return self.atom(mode, false, depth + 1);
        }
        if mode == Mode::Text {
            for (name, scope) in [
                ("path:", Scope::Path),
                ("file:", Scope::File),
                ("content:", Scope::Content),
                ("tag:", Scope::Tag),
                ("line:", Scope::Line),
                ("block:", Scope::Block),
                ("section:", Scope::Section),
                ("task:", Scope::Task(None)),
                ("task-todo:", Scope::Task(Some(false))),
                ("task-done:", Scope::Task(Some(true))),
            ] {
                if self.eat(name) {
                    self.space();
                    let inner = if matches!(scope, Scope::Task(_))
                        && (self.rest.is_empty() || self.rest.starts_with(')') || self.is_or())
                    {
                        Expr::Exists
                    } else {
                        let sub = if matches!(scope, Scope::Path | Scope::File | Scope::Tag) {
                            Mode::Scalar
                        } else {
                            Mode::Text
                        };
                        self.atom(sub, case, depth + 1)?
                    };
                    return Ok(Expr::In(scope, Box::new(inner)));
                }
            }
        }
        let quoted = self.eat("\"");
        let regex = !quoted && self.eat("/");
        let value = if quoted || regex {
            self.delimited(if regex { '/' } else { '"' })?
        } else if mode == Mode::Value && self.rest.starts_with(['<', '>']) {
            let op = if self.rest.as_bytes().get(1) == Some(&b'=') {
                2
            } else {
                1
            };
            let tail = self.rest[op..].trim_start();
            let end = tail
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '('))
                .unwrap_or(tail.len());
            let token = format!("{}{}", &self.rest[..op], &tail[..end]);
            self.rest = &tail[end..];
            token
        } else {
            let simple = self
                .rest
                .split(|c| c == ']' || c == ')' || (mode == Mode::Key && c == ':'))
                .next()
                .unwrap_or("")
                .trim_end();
            let phrase = matches!(mode, Mode::Key | Mode::Value)
                && !simple.contains(['(', '"', '/'])
                && !simple
                    .split_whitespace()
                    .any(|s| s == "OR" || s.starts_with('-'));
            let end = if phrase {
                simple.len()
            } else {
                self.rest
                    .find(|c: char| {
                        c.is_whitespace()
                            || matches!(c, '(' | ')' | '"')
                            || (matches!(mode, Mode::Key | Mode::Value) && c == ']')
                            || (mode == Mode::Key && c == ':')
                    })
                    .unwrap_or(self.rest.len())
            };
            let token = self.rest[..end].to_owned();
            self.rest = &self.rest[end..];
            token
        };
        if value.is_empty() && !(quoted && mode == Mode::Value) {
            return Err(EXPECTED);
        }
        if mode == Mode::Value && !regex && !quoted {
            if value == "null" {
                return Ok(Expr::Null);
            }
            for op in [">=", "<=", ">", "<"] {
                if let Some(num) = value.strip_prefix(op) {
                    let num = num.trim_start();
                    if let Some(date) = Calendar::parse(num) {
                        return Ok(Expr::Calendar(op, date, num.to_owned()));
                    }
                    let n = num
                        .parse::<f64>()
                        .ok()
                        .filter(|n| n.is_finite())
                        .ok_or("Укажите число, ГГГГ-ММ-ДД или дату со временем через T")?;
                    return Ok(Expr::Compare(op, n));
                }
            }
        }
        let pattern = if regex {
            value.clone()
        } else if matches!(mode, Mode::Key | Mode::Value) {
            format!(r"\A{}\z", regex::escape(&value))
        } else {
            regex::escape(&value)
        };
        let re = Pattern::new(&pattern, case)?;
        Ok(Expr::Pattern {
            case,
            re,
            literal: (!regex).then_some(value),
        })
    }
    fn delimited(&mut self, delimiter: char) -> Parsed<String> {
        let mut escaped = false;
        let mut out = String::new();
        for (i, c) in self.rest.char_indices() {
            if escaped {
                if c != delimiter && (delimiter == '/' || c != '\\') {
                    out.push('\\')
                }
                out.push(c);
                escaped = false;
            } else if c == '\\' {
                escaped = true
            } else if c == delimiter {
                self.rest = &self.rest[i + 1..];
                return Ok(out);
            } else {
                out.push(c)
            }
        }
        self.rest = "";
        Err(if delimiter == '/' {
            "Не закрыто регулярное выражение /…/"
        } else {
            "Не закрыта кавычка"
        })
    }
}
