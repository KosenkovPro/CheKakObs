//! Static page for an isolated WebKit process. All network decisions stay
//! with the owner of the tab. Link targets never become navigable URLs here.
use super::{Result, address, reader::redirect};
use base64::Engine;
use html5ever::tokenizer::{
    BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, states::RawKind,
};

/// Keep account identifiers, query strings and paths out of window titles.
pub fn origin(raw: &str) -> String {
    address(raw)
        .ok()
        .and_then(|s| url::Url::parse(&s).ok())
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_default()
}

pub const PREFIX: &str = r#"<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-src 'none'; object-src 'none'"><meta name="referrer" content="no-referrer"><style>img{max-width:100%;height:auto}pre{overflow:auto}body{overflow-wrap:anywhere}</style>"#;
pub const NAV: &str = "https://ckobs.invalid/link/";
pub const LIMIT: usize = 32 << 20;
const MAX_SOURCE: usize = 4 << 20;
const MAX_MARKUP: usize = 8 << 20;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Stylesheet,
}

pub struct Resource {
    pub url: String,
    pub kind: Kind,
    at: usize,
}

#[derive(Default)]
pub struct Snapshot {
    markup: String,
    links: Vec<String>,
    resources: Vec<Resource>,
}

impl Snapshot {
    pub fn resources(&self) -> &[Resource] {
        &self.resources
    }
    pub fn link(&self, index: usize) -> Option<&str> {
        self.links.get(index).map(String::as_str)
    }

    pub fn parse(url: &str, source: &str) -> Result<Self> {
        if source.len() > MAX_SOURCE || source.contains('\0') {
            return Err("Недопустимый размер или содержимое HTML".into());
        }
        let mut input = BufferQueue::default();
        input.push_back(source.into());
        let mut parser = Tokenizer::new(
            Builder {
                document: address(url)?
                    .split('#')
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
                base: address(url)?,
                ..Default::default()
            },
            Default::default(),
        );
        let _ = parser.feed(&mut input);
        parser.end();
        let mut builder = parser.sink;
        if builder.page.markup.len() > MAX_MARKUP {
            return Err("Страница превышает лимит разметки".into());
        }
        if builder.raw == Some("style") {
            builder.page.markup.push_str("</style>");
        }
        Ok(builder.page)
    }

    /// Insert only responses for known slots. No marker in untrusted input
    /// can redirect an insertion or inject an extra attribute.
    pub fn render(&self, assets: &[Option<Asset>]) -> Result<String> {
        let mut out = String::from(PREFIX);
        let mut start = 0;
        let mut pixels = 32_000_000;
        for (i, resource) in self.resources.iter().enumerate() {
            out.push_str(&self.markup[start..resource.at]);
            start = resource.at;
            if let Some(Some(asset)) = assets.get(i)
                && asset.kind == resource.kind
                && asset.pixels <= pixels
            {
                pixels -= asset.pixels;
                if out.len() + asset.value.len() > LIMIT {
                    return Err("Размер страницы превышает 32 МиБ".into());
                }
                out.push_str(&asset.value);
            }
        }
        out.push_str(&self.markup[start..]);
        if out.len() > LIMIT {
            return Err("Размер страницы превышает 32 МиБ".into());
        }
        Ok(out)
    }
}

pub struct Asset {
    kind: Kind,
    value: String,
    pixels: u64,
}
impl Asset {
    pub fn from_response(kind: Kind, mime: &str, bytes: &[u8]) -> Option<Self> {
        let content_type = mime;
        let mime = mime.split(';').next()?.trim().to_ascii_lowercase();
        let mut pixels = 0;
        let value = match kind {
            Kind::Stylesheet if mime == "text/css" && bytes.len() <= 512 * 1024 => {
                let css = super::reader::charset::decode(content_type, bytes, false).ok()?;
                if css.len() > 512 * 1024 || css.contains('\0') {
                    return None;
                }
                format!("<style>{}</style>", css.replace('<', r"\3c "))
            }
            Kind::Image if bytes.len() <= MAX_SOURCE => {
                let format = image::guess_format(bytes).ok()?;
                let expected = match format {
                    image::ImageFormat::Png => "image/png",
                    image::ImageFormat::Jpeg => "image/jpeg",
                    image::ImageFormat::WebP => "image/webp",
                    image::ImageFormat::Gif => "image/gif",
                    _ => return None,
                };
                if mime != expected {
                    return None;
                }
                let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
                    .into_dimensions()
                    .ok()?;
                pixels = u64::from(w) * u64::from(h);
                if w == 0 || h == 0 || pixels > 16_000_000 {
                    return None;
                }
                format!(
                    " src=\"data:{expected};base64,{}\"",
                    base64::engine::general_purpose::STANDARD.encode(bytes)
                )
            }
            _ => return None,
        };
        Some(Self {
            kind,
            value,
            pixels,
        })
    }
}

#[derive(Default)]
struct Builder {
    page: Snapshot,
    document: String,
    base: String,
    base_seen: bool,
    link_bytes: usize,
    visibility: super::visibility::Visibility,
    raw: Option<&'static str>,
}

fn escaped(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
}

const ELEMENTS: &str = "html head body main article section header footer nav aside address div span p br hr h1 h2 h3 h4 h5 h6 blockquote pre code kbd var samp sub sup a b i strong em small mark ins del s u abbr q time cite ruby rt rp bdi bdo wbr ol ul li dl dt dd figure figcaption img table caption colgroup col thead tbody tfoot tr th td details summary";

impl TokenSink for Builder {
    type Handle = ();
    fn process_token(&mut self, token: Token, _: u64) -> TokenSinkResult<()> {
        use TokenSinkResult::{Continue, RawData};
        if self.page.markup.len() > MAX_MARKUP {
            return Continue;
        }
        let tag = match token {
            Token::CharacterTokens(data) => {
                if self.visibility.suppressed() {
                    return Continue;
                }
                match self.raw {
                    None => escaped(&data, &mut self.page.markup),
                    Some("style") => self.page.markup.push_str(&data.replace('<', r"\3c ")),
                    _ => {}
                }
                return Continue;
            }
            Token::TagToken(tag) => tag,
            _ => return Continue,
        };
        let name = tag.name.as_ref();
        let open = tag.kind == TagKind::StartTag;
        if let Some(raw) = self.raw {
            if !open && name == raw {
                if raw == "style" && !self.visibility.suppressed() {
                    self.page.markup.push_str("</style>");
                }
                self.raw = None;
            }
            return Continue;
        }
        if open {
            for raw in [
                "script", "style", "iframe", "noscript", "textarea", "title", "xmp", "noembed",
            ] {
                if name == raw {
                    if raw == "style" && !self.visibility.suppressed() {
                        self.page.markup.push_str("<style>");
                    }
                    self.raw = Some(raw);
                    return RawData(match raw {
                        "script" => RawKind::ScriptData,
                        "title" | "textarea" => RawKind::Rcdata,
                        _ => RawKind::Rawtext,
                    });
                }
            }
        }
        if self.visibility.ignore(&tag, false) {
            return Continue;
        }
        let attr = |key: &str| {
            tag.attrs
                .iter()
                .find(|a| a.name.local.as_ref() == key)
                .map(|a| a.value.as_ref().trim())
                .filter(|v| !v.is_empty() && v.len() <= 8192)
        };
        let target = |key| attr(key).and_then(|v| redirect(&self.base, v).ok());
        if name == "base" && open && !self.base_seen {
            if let Some(url) = target("href") {
                self.base = url;
                self.base_seen = true;
            }
            return Continue;
        }
        let stylesheet = name == "link"
            && open
            && attr("rel").is_some_and(|s| s.eq_ignore_ascii_case("stylesheet"));
        if !stylesheet && !ELEMENTS.split_ascii_whitespace().any(|t| t == name) {
            return Continue;
        }
        let out = &mut self.page.markup;
        if !open {
            out.push_str("</");
            out.push_str(name);
            out.push('>');
            return Continue;
        }
        if !stylesheet {
            out.push('<');
            out.push_str(name);
            for a in &tag.attrs {
                let key = a.name.local.as_ref();
                if matches!(
                    key,
                    "id" | "class"
                        | "lang"
                        | "title"
                        | "dir"
                        | "style"
                        | "alt"
                        | "height"
                        | "width"
                        | "rowspan"
                        | "colspan"
                        | "start"
                        | "open"
                        | "hidden"
                ) {
                    out.push(' ');
                    out.push_str(key);
                    out.push_str("=\"");
                    escaped(&a.value, out);
                    out.push('"');
                }
            }
        }
        if name == "a"
            && self.page.links.len() < 4096
            && self.link_bytes < 2_000_000
            && let Some(url) = target("href")
        {
            if let Some((document, fragment)) = url.split_once('#')
                && document == self.document
            {
                out.push_str(" href=\"#");
                escaped(fragment, out);
                out.push('"');
            } else {
                self.link_bytes += url.len();
                out.push_str(&format!(" href=\"{NAV}{}\"", self.page.links.len()));
                self.page.links.push(url);
            }
        }
        if (stylesheet || name == "img")
            && self.page.resources.len() < 64
            && let Some(url) = target(if stylesheet { "href" } else { "src" })
        {
            self.page.resources.push(Resource {
                url,
                kind: if stylesheet {
                    Kind::Stylesheet
                } else {
                    Kind::Image
                },
                at: out.len(),
            });
        }
        if !stylesheet {
            out.push('>');
        }
        Continue
    }
}
