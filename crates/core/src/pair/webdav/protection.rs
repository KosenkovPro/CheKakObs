//! Client-only payload protection. Object names deliberately remain readable.
//! A separate identifier in the wire name prevents silent plaintext fallback.
use super::*;
use aws_lc_rs::{
    aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey},
    rand,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::sync::Arc;
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"CKOBS\0\x01\0";
const OVERHEAD: usize = 8 + 8 + 12 + 16;
pub const MAX_STORED_FILE: usize = journal::MAX_FILE + OVERHEAD;
const INVALID_KEY: &str = "Нужен ключ CheKak Sync из команды ckobs sync:key";
const MISMATCH: &str = "Другой ключ или режим шифрования. Проверьте ключ и выберите отдельную папку для зашифрованных файлов";
const CORRUPT: &str =
    "Не удалось подтвердить содержимое зашифрованного файла. Проверьте ключ, путь и версию";

pub(super) struct Key {
    cipher: RandomizedNonceKey,
    id: [u8; 8],
    label: String,
}

fn identifier(bytes: &[u8]) -> [u8; 8] {
    let digest = blake3::derive_key("CheKakObs sync key identifier v1", bytes);
    let mut id = [0; 8];
    id.copy_from_slice(&digest[..8]);
    id
}

pub fn generate_sync_key() -> Result<String> {
    let mut bytes = Zeroizing::new([0u8; 40]);
    rand::fill(&mut bytes[..32]).map_err(|_| "Не удалось создать ключ")?;
    let id = identifier(&bytes[..32]);
    bytes[32..].copy_from_slice(&id);
    Ok(format!("ck1_{}", URL_SAFE_NO_PAD.encode(&bytes[..])))
}

fn label(id: &[u8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn split_name(path: &str) -> Result<Option<(&str, &str)>> {
    if !path.to_ascii_lowercase().ends_with(".ckenc") {
        return Ok(None);
    }
    let (path, id) = path
        .strip_suffix(".ckenc")
        .and_then(|p| p.rsplit_once(".ck1-"))
        .ok_or(MISMATCH)?;
    if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) || !supported(path) {
        return Err(MISMATCH.into());
    }
    Ok(Some((path, id)))
}

/// Strip only a validated wire suffix. Plain names are returned unchanged.
pub fn server_logical_path(path: &str) -> Result<&str> {
    Ok(split_name(path)?.map_or(path, |(logical, _)| logical))
}

pub fn server_key_id(path: &str) -> Result<Option<&str>> {
    Ok(split_name(path)?.map(|(_, id)| id))
}

fn supported(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".md") || attachment_path(path)
}

// The server can validate framing only. The client authenticates before use.
pub(super) fn server_envelope(path: &str, bytes: &[u8]) -> Result<bool> {
    let Some((_, id)) = split_name(path)? else {
        return Ok(false);
    };
    if bytes.len() < OVERHEAD
        || bytes.len() > MAX_STORED_FILE
        || !bytes.starts_with(MAGIC)
        || id != label(&bytes[8..16])
    {
        return Err(CORRUPT.into());
    }
    Ok(true)
}

impl Endpoint {
    pub fn with_sync_key(mut self, raw: &str) -> Result<Self> {
        if raw.is_empty() {
            self.protection = None;
            return Ok(self);
        }
        self.protection = Some(Arc::new(Key::parse(raw)?));
        Ok(self)
    }

    pub fn key_id(&self) -> Option<&str> {
        self.protection.as_ref().map(|k| k.label.as_str())
    }

    pub(super) fn logical_path<'a>(
        &self,
        path: &'a str,
        size: &mut Option<u64>,
    ) -> Result<&'a str> {
        match (self.key_id(), split_name(path)?) {
            (Some(expected), Some((original, id))) if expected == id => {
                self.file_url(original)?;
                if let Some(len) = size {
                    *len = len.checked_sub(OVERHEAD as u64).ok_or(CORRUPT)?;
                }
                Ok(original)
            }
            (None, None) => Ok(path),
            (Some(_), None) if !supported(path) => Ok(path),
            _ => Err(MISMATCH.into()),
        }
    }

    pub(super) fn object_url(&self, path: &str) -> Result<Url> {
        self.file_url(path)?;
        if let Some(id) = self.key_id() {
            self.file_url(&format!("{path}.ck1-{id}.ckenc"))
        } else {
            self.file_url(path)
        }
    }

    pub(super) fn seal_object(&self, path: &str, mut bytes: Vec<u8>) -> Result<Vec<u8>> {
        let Some(key) = &self.protection else {
            return Ok(bytes);
        };
        if bytes.len() > journal::MAX_FILE {
            return Err(LIMIT.into());
        }
        let aad = [MAGIC.as_slice(), &key.id, path.as_bytes()].concat();
        let nonce = key
            .cipher
            .seal_in_place_append_tag(Aad::from(aad), &mut bytes)
            .map_err(|_| "Не удалось зашифровать файл")?;
        Ok([MAGIC.as_slice(), &key.id, nonce.as_ref(), bytes.as_slice()].concat())
    }

    pub(super) fn read_object(
        &self,
        path: &str,
        tag: &str,
        limit: usize,
        get: impl FnOnce(&str, &str, usize) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let url = self.object_url(path)?;
        let Some(key) = &self.protection else {
            let bytes = get(url.as_str(), tag, limit)?;
            if bytes.starts_with(MAGIC) {
                return Err(MISMATCH.into());
            }
            return Ok(bytes);
        };
        let bytes = get(url.as_str(), tag, limit.checked_add(OVERHEAD).ok_or(LIMIT)?)?;
        key.open(path, bytes, limit)
    }
}

impl Key {
    fn parse(raw: &str) -> Result<Self> {
        let encoded = raw.strip_prefix("ck1_").ok_or(INVALID_KEY)?;
        let bytes = Zeroizing::new(URL_SAFE_NO_PAD.decode(encoded).map_err(|_| INVALID_KEY)?);
        if bytes.len() != 40 {
            return Err(INVALID_KEY.into());
        }
        let id = identifier(&bytes[..32]);
        if bytes[32..] != id {
            return Err(INVALID_KEY.into());
        }
        let cipher =
            RandomizedNonceKey::new(&AES_256_GCM, &bytes[..32]).map_err(|_| INVALID_KEY)?;
        Ok(Self {
            cipher,
            id,
            label: label(&id),
        })
    }

    fn open(&self, path: &str, mut bytes: Vec<u8>, limit: usize) -> Result<Vec<u8>> {
        if bytes.len() < OVERHEAD
            || bytes.len() - OVERHEAD > limit
            || !bytes.starts_with(MAGIC)
            || bytes[8..16] != self.id
        {
            return Err(CORRUPT.into());
        }
        let nonce = Nonce::try_assume_unique_for_key(&bytes[16..28]).map_err(|_| CORRUPT)?;
        let aad = [MAGIC.as_slice(), &self.id, path.as_bytes()].concat();
        let opened = self
            .cipher
            .open_in_place(nonce, Aad::from(aad), &mut bytes[28..])
            .map_err(|_| CORRUPT)?;
        Ok(opened.to_vec())
    }
}

/// Client-side access to a local copy of the sync server's version history.
pub struct ArchiveKey(Key);

impl ArchiveKey {
    pub fn from_reader(mut input: impl std::io::Read) -> Result<Self> {
        // A key line is 58 ASCII bytes, optionally followed by LF or CRLF.
        let mut buf = Zeroizing::new([0u8; 61]);
        let mut used = 0;
        loop {
            let count = input.read(&mut buf[used..]).map_err(|_| INVALID_KEY)?;
            if count == 0 {
                break;
            }
            used += count;
            if used == buf.len() {
                return Err(INVALID_KEY.into());
            }
        }
        let raw = std::str::from_utf8(&buf[..used]).map_err(|_| INVALID_KEY)?;
        let raw = raw
            .strip_suffix("\r\n")
            .or_else(|| raw.strip_suffix('\n'))
            .unwrap_or(raw);
        Ok(Self(Key::parse(raw)?))
    }

    pub fn id(&self) -> &str {
        &self.0.label
    }

    pub fn open_note(&self, path: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
        self.0.open(path, bytes, 8 * 1024 * 1024)
    }
}

pub const MAX_ARCHIVE_NOTE: usize = 8 * 1024 * 1024 + OVERHEAD;

#[test]
fn archive_key_reads_existing_sync_notes_with_exact_paths_and_line_endings() {
    let secret = generate_sync_key().unwrap();
    let endpoint = Endpoint::parse("https://example.invalid/")
        .unwrap()
        .with_sync_key(&secret)
        .unwrap();
    let path = "Notes/Обзор #1.md";
    let original = "\u{feff}---\r\nkey: yes\r\n---\r\nТекст\r\n".as_bytes();
    let sealed = endpoint.seal_object(path, original.to_vec()).unwrap();
    for suffix in ["", "\n", "\r\n"] {
        let line = format!("{secret}{suffix}");
        let key = ArchiveKey::from_reader(line.as_bytes()).unwrap();
        assert_eq!(Some(key.id()), endpoint.key_id());
        assert_eq!(key.open_note(path, sealed.clone()).unwrap(), original);
    }
    for input in [
        "".to_owned(),
        format!("{secret}\n\n"),
        format!("{secret}\n{secret}"),
    ] {
        assert!(ArchiveKey::from_reader(input.as_bytes()).is_err());
    }
}
