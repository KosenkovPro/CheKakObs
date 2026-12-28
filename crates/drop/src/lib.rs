//! Synchronous bridge for GPUI 0.3.0's path-only external drag events.
//! Text is never encoded as a path or written to the system clipboard.
use std::cell::Cell;

pub const LIMIT: usize = 1_048_576;

#[derive(Default)]
pub struct Payload {
    pub html: Option<String>,
    pub plain: Option<String>,
}

impl std::fmt::Debug for Payload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Payload")
            .field("html", &self.html.is_some())
            .field("plain", &self.plain.is_some())
            .finish()
    }
}

impl Payload {
    // Some browsers offer a link as text/uri-list without any other textual
    // representation. Ignore comments and never expose local file URIs as notes.
    pub fn web_uris(list: &str) -> Option<Self> {
        if list.len() > LIMIT {
            return None;
        }
        let mut plain = String::new();
        for line in list
            .lines()
            .filter(|s| !s.is_empty() && !s.starts_with('#'))
        {
            if !line.starts_with("https://") && !line.starts_with("http://") {
                return None;
            }
            if !plain.is_empty() {
                plain.push('\n');
            }
            plain.push_str(line);
        }
        Some(Self {
            plain: Some(clean(plain)?),
            html: None,
        })
    }

    pub fn from_bytes(bytes: &[u8], html: bool) -> Option<Self> {
        if bytes.len() > LIMIT + 1 {
            return None;
        }
        let text = if let Some((bom, body)) = bytes.split_at_checked(2)
            && matches!(bom, [0xff, 0xfe] | [0xfe, 0xff])
        {
            if !body.len().is_multiple_of(2) {
                return None;
            }
            let units = body.chunks_exact(2).map(|p| {
                if bom[0] == 0xff {
                    u16::from_le_bytes([p[0], p[1]])
                } else {
                    u16::from_be_bytes([p[0], p[1]])
                }
            });
            char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .ok()?
        } else {
            std::str::from_utf8(bytes)
                .ok()?
                .trim_start_matches('\u{feff}')
                .to_owned()
        };
        let value = clean(text)?;
        Some(if html {
            Self {
                html: Some(value),
                plain: None,
            }
        } else {
            Self {
                plain: Some(value),
                html: None,
            }
        })
    }
}

pub fn clean(mut value: String) -> Option<String> {
    if value.ends_with('\0') {
        value.pop();
    }
    (!value.is_empty() && value.len() <= LIMIT && !value.contains('\0')).then_some(value)
}

thread_local! {
    static CURRENT: Cell<Option<Payload>> = const {Cell::new(None)};
}

/// Called by the editor's drop handler only for an empty ExternalPaths drag.
pub fn take() -> Option<Payload> {
    CURRENT.take()
}

pub fn dispatch<T>(value: Option<Payload>, submit: impl FnOnce() -> T) -> T {
    struct Restore(Option<Payload>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.set(self.0.take());
        }
    }
    let _scope = Restore(CURRENT.replace(value));
    submit()
}
