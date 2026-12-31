//! Inert HTML projection for Bases. Only text, style flags and numeric gauges
//! leave this tokenizer. Attributes are never passed to a browser or resolver.
use super::{Result, Value};
use html5ever::tokenizer::{
    BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, states::RawKind,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HtmlStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub underline: bool,
    pub highlight: bool,
    pub code: bool,
    pub color: Option<u32>,
    pub background: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HtmlRun {
    pub start: usize,
    pub end: usize,
    pub style: HtmlStyle,
    pub progress: Option<f32>,
}

#[derive(Default)]
struct Fragment {
    stack: Vec<(String, HtmlStyle, bool)>,
    text: String,
    runs: Vec<HtmlRun>,
    failed: bool,
    space: bool,
    newline: bool,
}

fn color(s: &str) -> Option<u32> {
    let hex = s.trim().strip_prefix('#')?;
    if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok(),
        3 => u32::from_str_radix(&hex.chars().flat_map(|c| [c, c]).collect::<String>(), 16).ok(),
        _ => None,
    }
}

impl Fragment {
    fn push(&mut self, data: &str, style: HtmlStyle, progress: Option<f32>) {
        let start = self.text.len();
        for c in data.chars() {
            if c.is_ascii_whitespace() {
                self.space = true;
                continue;
            }
            if self.newline {
                self.text.push('\n');
            } else if self.space && !self.text.is_empty() {
                self.text.push(' ');
            }
            self.newline = false;
            self.space = false;
            self.text.push(c);
        }
        let end = self.text.len();
        if start == end || (style == HtmlStyle::default() && progress.is_none()) {
            return;
        }
        if let Some(last) = self.runs.last_mut()
            && last.end == start
            && last.style == style
            && last.progress.is_none()
            && progress.is_none()
        {
            last.end = end;
        } else if self.runs.len() < 512 {
            self.runs.push(HtmlRun {
                start,
                end,
                style,
                progress,
            });
        } else {
            self.failed = true;
        }
    }
}

impl TokenSink for Fragment {
    type Handle = ();
    fn process_token(&mut self, token: Token, _: u64) -> TokenSinkResult<()> {
        use TokenSinkResult::{Continue, RawData};
        if self.failed {
            return Continue;
        }
        let (mut style, hidden) = self.stack.last().map(|f| (f.1, f.2)).unwrap_or_default();
        let tag = match token {
            Token::CharacterTokens(data) if !hidden => {
                self.push(&data, style, None);
                return Continue;
            }
            Token::TagToken(tag) => tag,
            _ => return Continue,
        };
        let name = tag.name.as_ref();
        if !hidden
            && !self.text.is_empty()
            && matches!(
                name,
                "br" | "hr" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
            )
        {
            self.newline = true;
        }
        if tag.kind == TagKind::EndTag {
            if let Some(i) = self.stack.iter().rposition(|f| f.0 == name) {
                self.stack.truncate(i);
            }
            return Continue;
        }
        let attr = |key: &str| {
            tag.attrs
                .iter()
                .find(|a| a.name.local.as_ref() == key)
                .map(|a| a.value.as_ref())
        };
        let mut hide = hidden
            || attr("hidden").is_some()
            || matches!(
                name,
                "script"
                    | "style"
                    | "iframe"
                    | "object"
                    | "template"
                    | "noscript"
                    | "head"
                    | "title"
                    | "svg"
                    | "math"
                    | "audio"
                    | "video"
                    | "canvas"
            );
        if !hide {
            for rule in attr("style").unwrap_or_default().split(';') {
                let Some((key, value)) = rule.split_once(':') else {
                    continue;
                };
                match (key.trim(), value.trim()) {
                    ("color", v) => style.color = color(v).or(style.color),
                    ("background" | "background-color", v) => {
                        style.background = color(v).or(style.background)
                    }
                    ("font-weight", "bold" | "700" | "800" | "900") => style.bold = true,
                    ("font-style", "italic") => style.italic = true,
                    ("text-decoration", "underline") => style.underline = true,
                    ("text-decoration", "line-through") => style.strike = true,
                    ("display", "none") => hide = true,
                    _ => {}
                }
            }
        }
        if !hide {
            match name {
                "b" | "strong" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => style.bold = true,
                "em" | "i" => style.italic = true,
                "s" | "del" | "strike" => style.strike = true,
                "u" | "ins" => style.underline = true,
                "mark" => style.highlight = true,
                "code" | "kbd" | "samp" => style.code = true,
                "font" => style.color = attr("color").and_then(color).or(style.color),
                "img" => self.push(attr("alt").unwrap_or_default(), style, None),
                "progress" | "meter" => {
                    let number = |k| {
                        attr(k)
                            .and_then(|s| s.trim().parse::<f64>().ok())
                            .filter(|n| n.is_finite())
                    };
                    let min = if name == "meter" {
                        number("min").unwrap_or(0.)
                    } else {
                        0.
                    };
                    let max = number("max")
                        .filter(|n| *n > min)
                        .unwrap_or_else(|| 1.0_f64.max(min));
                    let ratio = (number("value").unwrap_or(0.) - min) / (max - min);
                    let ratio = if ratio.is_finite() {
                        ratio.clamp(0., 1.) as f32
                    } else {
                        0.
                    };
                    self.push(&format!("{:.0}%", ratio * 100.), style, Some(ratio));
                    hide = true;
                }
                _ => {}
            }
        }
        if matches!(
            name,
            "br" | "hr"
                | "input"
                | "img"
                | "meta"
                | "link"
                | "base"
                | "source"
                | "area"
                | "col"
                | "embed"
                | "track"
                | "wbr"
                | "param"
        ) {
            return Continue;
        }
        if self.stack.len() >= 64 {
            self.failed = true;
            return Continue;
        }
        if !tag.self_closing || matches!(name, "script" | "style" | "iframe" | "noscript") {
            self.stack.push((name.into(), style, hide));
        }
        match name {
            "script" => RawData(RawKind::ScriptData),
            "style" | "iframe" | "noscript" => RawData(RawKind::Rawtext),
            "title" | "textarea" => RawData(RawKind::Rcdata),
            _ => Continue,
        }
    }
}

pub(super) fn text(value: &Value) -> Option<&str> {
    value.get("$html")?.as_str()
}

pub(super) fn parse(value: &Value) -> Result<Value> {
    if value.is_null() {
        return Ok(Value::Null);
    }
    let raw = value.as_str().ok_or("html ожидает строку")?;
    if raw.len() > 65536 {
        return Err("HTML в формуле больше 64 КиБ".into());
    }
    let mut q = BufferQueue::default();
    q.push_back(raw.into());
    let mut tokenizer = Tokenizer::new(Fragment::default(), Default::default());
    let _ = tokenizer.feed(&mut q);
    tokenizer.end();
    let part = tokenizer.sink;
    if part.failed {
        return Err("Слишком сложная разметка HTML в формуле".into());
    }
    Ok(serde_json::json!({"$html":part.text,"runs":part.runs}))
}
