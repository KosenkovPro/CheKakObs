//! Decode only the response body. Local notes keep their original codec.
use super::*;
use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};
use std::borrow::Cow;

const BAD: &str = "Кодировка страницы не поддерживается или данные повреждены";
const LARGE: &str = "Документ превышает 4 МиБ";

fn parameter(content_type: &str) -> Result<Option<&'static Encoding>> {
    let mut found = None;
    let mut quoted = false;
    let mut escaped = false;
    // A quoted parameter can itself contain "; charset=...".
    for part in content_type
        .split(|ch| {
            if escaped {
                escaped = false;
            } else if quoted && ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = !quoted;
            } else if !quoted && ch == ';' {
                return true;
            }
            false
        })
        .skip(1)
    {
        let Some((key, raw)) = part.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("charset") {
            continue;
        }
        let label = raw.trim().trim_matches(['"', '\'']);
        let enc = Encoding::for_label_no_replacement(label.as_bytes()).ok_or(BAD)?;
        if found.is_some_and(|prior| prior != enc) {
            return Err(BAD.into());
        }
        found = Some(enc);
    }
    if quoted || escaped {
        return Err(BAD.into());
    }
    Ok(found)
}

#[derive(Default)]
struct Declaration {
    encoding: Option<Result<&'static Encoding>>,
    done: bool,
}

impl TokenSink for Declaration {
    type Handle = ();
    fn process_token(&mut self, token: Token, _: u64) -> TokenSinkResult<()> {
        use TokenSinkResult::{Continue, RawData};
        if self.done || self.encoding.is_some() {
            return Continue;
        }
        let Token::TagToken(tag) = token else {
            return Continue;
        };
        let name = tag.name.as_ref();
        if tag.kind != TagKind::StartTag {
            if name == "head" {
                self.done = true;
            }
            return Continue;
        }
        match name {
            "body" | "frameset" => self.done = true,
            "script" => return RawData(RawKind::ScriptData),
            "title" | "textarea" => return RawData(RawKind::Rcdata),
            "style" | "noscript" | "iframe" | "xmp" | "noembed" => {
                return RawData(RawKind::Rawtext);
            }
            "meta" => {
                let attr = |key: &str| {
                    tag.attrs
                        .iter()
                        .find(|a| a.name.local.as_ref() == key)
                        .map(|a| a.value.as_ref().trim())
                };
                if let Some(label) = attr("charset") {
                    self.encoding = Some(
                        Encoding::for_label_no_replacement(label.as_bytes())
                            .ok_or_else(|| BAD.into()),
                    );
                } else if attr("http-equiv").is_some_and(|s| s.eq_ignore_ascii_case("content-type"))
                    && let Some(value) = attr("content")
                {
                    self.encoding = parameter(value).transpose();
                }
            }
            _ => (),
        }
        Continue
    }
}

fn declared(data: &[u8]) -> Result<Option<&'static Encoding>> {
    // Parse only ASCII syntax in the first 1024 bytes. Raw text elements
    // and commented-out declarations must not choose a different encoding.
    let prefix = String::from_utf8_lossy(&data[..data.len().min(1024)]);
    let mut queue = BufferQueue::default();
    queue.push_back(prefix.as_ref().into());
    let mut parser = Tokenizer::new(Declaration::default(), Default::default());
    let _ = parser.feed(&mut queue);
    parser.end();
    let encoding = parser.sink.encoding.transpose()?;
    Ok(encoding.map(|enc| {
        if enc == UTF_16LE || enc == UTF_16BE {
            UTF_8
        } else {
            enc
        }
    }))
}

fn stylesheet(data: &[u8]) -> Result<&'static Encoding> {
    let Some(rest) = data[..data.len().min(1024)].strip_prefix(b"@charset \"") else {
        return Ok(UTF_8);
    };
    let end = rest.iter().position(|b| *b == b'"').ok_or(BAD)?;
    if rest.get(end + 1) != Some(&b';') {
        return Err(BAD.into());
    }
    let enc = Encoding::for_label_no_replacement(&rest[..end]).ok_or(BAD)?;
    Ok(if enc == UTF_16LE || enc == UTF_16BE {
        UTF_8
    } else {
        enc
    })
}

pub(in crate::web) fn decode<'a>(
    content_type: &str,
    data: &'a [u8],
    html: bool,
) -> Result<Cow<'a, str>> {
    if data.len() > 4 << 20 {
        return Err(LARGE.into());
    }
    let (enc, skip) = if let Some(bom) = Encoding::for_bom(data) {
        bom
    } else if let Some(http) = parameter(content_type)? {
        (http, 0)
    } else if html {
        (declared(data)?.unwrap_or(UTF_8), 0)
    } else if content_type
        .split(';')
        .next()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("text/css"))
    {
        (stylesheet(data)?, 0)
    } else {
        (UTF_8, 0)
    };
    let text = enc
        .decode_without_bom_handling_and_without_replacement(&data[skip..])
        .ok_or(BAD)?;
    if text.len() > 4 << 20 {
        return Err(LARGE.into());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_meta_bom_and_invalid_sequences() {
        let bytes = b"<!-- <meta charset=utf-8> --><script>'<meta charset=utf-8>'</script><meta charset=windows-1251><p>\xcf\xf0\xe8\xe2\xe5\xf2</p>";
        let (doc, text) = extract_with_source("https://example.test/", "text/html", bytes).unwrap();
        assert_eq!(doc.text.trim(), "Привет");
        assert!(text.contains("Привет"));
        assert!(decode("text/html; charset=utf-8", bytes, true).is_err());
        assert_eq!(
            decode(
                "text/plain; charset=windows-1251",
                b"\xff\xfe\x10\x04",
                false
            )
            .unwrap(),
            "А"
        );
        assert_eq!(
            decode(
                r#"text/plain; x="a\"; charset=bad"; charset="windows-1251""#,
                b"\xc0",
                false
            )
            .unwrap(),
            "А"
        );
        assert!(decode("text/plain; charset=\"utf-8", b"text", false).is_err());
        assert!(decode("text/plain; charset=utf-8; charset=koi8-r", b"text", false).is_err());
        assert!(decode("text/plain", b"\xff", false).is_err());
        let css = b"@charset \"windows-1251\"; .x{content:'\xc0'}";
        assert!(decode("text/css", css, false).unwrap().contains("'А'"));
        assert!(decode("text/css; charset=utf-8", css, false).is_err());
    }
}
