//! Text-only network documents. No DOM execution or subresource requests.
use super::{Result, address};
use html5ever::tokenizer::{
    BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, states::RawKind,
};

pub fn redirect(from: &str, location: &str) -> Result<String> {
    let base = url::Url::parse(from).map_err(|_| "Некорректный адрес")?;
    let next = base
        .join(location)
        .map_err(|_| "Некорректный адрес перенаправления")?;
    if base.scheme() == "https" && next.scheme() != "https" {
        return Err("Переход с HTTPS на незащищённое соединение заблокирован".into());
    }
    address(next.as_str())
}

#[derive(Default)]
pub struct Document {
    pub title: String,
    pub text: String,
    pub links: Vec<Link>,
    pub anchors: std::collections::HashMap<String, usize>,
    pub truncated: bool,
}
pub struct Link {
    pub range: std::ops::Range<usize>,
    pub url: String,
}

pub fn anchor(url: &str, anchors: &std::collections::HashMap<String, usize>) -> Option<usize> {
    let fragment = url.split_once('#')?.1;
    let id = percent_encoding::percent_decode_str(fragment)
        .decode_utf8()
        .ok()?;
    anchors.get(id.as_ref()).copied()
}

#[derive(Default)]
struct Extract {
    base: String,
    base_seen: bool,
    pending: Option<(usize, String)>,
    links: Vec<Link>,
    anchors: std::collections::HashMap<String, usize>,
    link_bytes: usize,
    truncated: bool,
    title: String,
    text: String,
    title_open: bool,
    visibility: super::visibility::Visibility,
    skip: Option<&'static str>,
    pre: bool,
    space: bool,
}
impl Extract {
    fn append_text(&mut self, data: &str) {
        if self.pre {
            self.text.push_str(data);
            return;
        }
        for c in data.chars() {
            if c.is_whitespace() {
                self.space = true;
                continue;
            }
            if self.space && !self.text.is_empty() && !self.text.ends_with(['\t', '\n']) {
                self.text.push(' ');
            }
            self.space = false;
            self.text.push(c);
        }
    }

    fn finish_link(&mut self) {
        let Some((start, url)) = self.pending.take() else {
            return;
        };
        let raw = &self.text[start..];
        let label = raw.trim();
        if label.is_empty() {
            return;
        }
        let left = start + raw.len() - raw.trim_start().len();
        self.link_bytes += url.len();
        self.links.push(Link {
            range: left..left + label.len(),
            url,
        });
    }
}
impl TokenSink for Extract {
    type Handle = ();
    fn process_token(&mut self, token: Token, _: u64) -> TokenSinkResult<()> {
        use TokenSinkResult::{Continue, RawData};
        match token {
            Token::TagToken(tag) => {
                let name = tag.name.as_ref();
                let open = tag.kind == TagKind::StartTag;
                if let Some(skip) = self.skip {
                    if !open && name == skip {
                        self.skip = None;
                    }
                    return Continue;
                }
                if name == "title" {
                    self.title_open = open && !self.visibility.suppressed();
                    if open {
                        if !self.title_open {
                            self.skip = Some("title");
                        }
                        return RawData(RawKind::Rcdata);
                    }
                }
                if open {
                    for element in [
                        "script", "style", "iframe", "noscript", "textarea", "xmp", "noembed",
                    ] {
                        if name == element {
                            self.skip = Some(element);
                            return RawData(match element {
                                "script" => RawKind::ScriptData,
                                "textarea" => RawKind::Rcdata,
                                _ => RawKind::Rawtext,
                            });
                        }
                    }
                }
                if self.visibility.ignore(&tag, true) {
                    return Continue;
                }
                if name == "a" {
                    self.finish_link();
                }
                if open {
                    for attr in &tag.attrs {
                        let key = attr.name.local.as_ref();
                        let value = attr.value.as_ref().trim();
                        if key == "id" || (name == "a" && key == "name") {
                            if !value.is_empty()
                                && value.len() <= 1024
                                && self.anchors.len() < 16384
                            {
                                self.anchors
                                    .entry(value.to_string())
                                    .or_insert(self.text.len());
                            }
                        } else if key == "href" && value.len() <= 8192 && !value.is_empty() {
                            if name == "base" && !self.base_seen {
                                self.base_seen = true;
                                if let Ok(url) = redirect(&self.base, value) {
                                    self.base = url;
                                }
                            } else if name == "a" {
                                if self.links.len() >= 4096 || self.link_bytes >= 2_000_000 {
                                    self.truncated = true;
                                } else if let Ok(url) = redirect(&self.base, value) {
                                    self.pending = Some((self.text.len(), url));
                                }
                            }
                        }
                    }
                }
                if name == "pre" {
                    self.pre = open;
                }
                // Preserve image-only link labels in the reader, without
                // issuing a network request or inventing a description.
                if open
                    && name == "img"
                    && let Some(alt) = tag
                        .attrs
                        .iter()
                        .find(|a| a.name.local.as_ref() == "alt")
                        .map(|a| a.value.as_ref().trim())
                        .filter(|s| !s.is_empty())
                {
                    self.append_text(alt);
                }
                if matches!(
                    name,
                    "p" | "br"
                        | "hr"
                        | "li"
                        | "div"
                        | "pre"
                        | "blockquote"
                        | "tr"
                        | "section"
                        | "article"
                        | "header"
                        | "footer"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "h5"
                        | "h6"
                        | "dt"
                        | "dd"
                ) {
                    if !self.text.is_empty() && !self.text.ends_with('\n') {
                        self.text.push('\n');
                    }
                    self.space = false;
                } else if matches!(name, "td" | "th")
                    && open
                    && !self.text.is_empty()
                    && !self.text.ends_with('\n')
                {
                    self.text.push('\t');
                    self.space = false;
                }
            }
            Token::CharacterTokens(data)
                if self.skip.is_none() && !self.visibility.suppressed() =>
            {
                if self.title_open {
                    self.title.push_str(&data);
                } else {
                    self.append_text(&data);
                }
            }
            _ => {}
        }
        Continue
    }
}

pub(super) mod charset;

pub fn extract(url: &str, content_type: &str, data: &[u8]) -> Result<Document> {
    extract_with_source(url, content_type, data).map(|(doc, _)| doc)
}

/// The reader and the sanitized visual snapshot must see identical Unicode.
pub fn extract_with_source<'a>(
    url: &str,
    content_type: &str,
    data: &'a [u8],
) -> Result<(Document, std::borrow::Cow<'a, str>)> {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !matches!(mime.as_str(), "text/plain" | "text/html") {
        return Err("Для чтения нужен HTML или обычный текст".into());
    }
    let decoded = charset::decode(content_type, data, mime == "text/html")?;
    let raw = decoded.as_ref();
    let doc = match mime.as_str() {
        "text/plain" => Document {
            text: raw.to_owned(),
            ..Default::default()
        },
        "text/html" => {
            let mut queue = BufferQueue::default();
            queue.push_back(raw.into());
            let mut tokenizer = Tokenizer::new(
                Extract {
                    base: address(url)?,
                    ..Default::default()
                },
                Default::default(),
            );
            let _ = tokenizer.feed(&mut queue);
            tokenizer.end();
            tokenizer.sink.finish_link();
            let Extract {
                title,
                text,
                links,
                anchors,
                truncated,
                ..
            } = tokenizer.sink;
            Document {
                title: title
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(100)
                    .collect(),
                text,
                links,
                anchors,
                truncated,
            }
        }
        _ => return Err("Для чтения нужен HTML или обычный текст".into()),
    };
    let text = &doc.text;
    if text.trim().is_empty() || text.contains('\0') {
        return Err("Нет текста для чтения".into());
    }
    if text.len() > 2_000_000 {
        return Err("Текст страницы превышает 2 МБ".into());
    }
    Ok((doc, decoded))
}
