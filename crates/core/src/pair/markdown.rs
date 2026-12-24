use super::*;
use std::io::Read;

// Hash the original bytes, including BOM and line endings. Only a preview or
// transfer needs to keep the text. Scanning does not build a link index.
pub(super) fn inspect(
    v: &Vault,
    path: &str,
    present: bool,
    keep: bool,
    progress: Option<&Progress>,
) -> Result<Option<(Stamp, String)>> {
    v.validate_note_path(path)?;
    if !present {
        ensure_missing(v, path)?;
        return Ok(None);
    }
    let file = fs::File::open(v.canonical_file(path)?).map_err(err)?;
    let before = file.metadata().map_err(err)?;
    let length = usize::try_from(before.len()).map_err(err)?;
    let mut reader = (&file).take(before.len().saturating_add(1));
    let mut digest = blake3::Hasher::new();
    let mut revision = v.revision_hasher(path);
    let mut raw = String::new();
    let mut buf = vec![0u8; length.min(64 * 1024) + 4];
    let mut carry = 0;
    let mut total = 0u64;
    let mut pending_cr = false;
    let mut crlf = None;
    const MIXED: &str = "Смешанные окончания строк";
    const UTF8: &str = "Требуется UTF-8";
    loop {
        if let Some(p) = progress {
            p.check()?;
        }
        let n = reader.read(&mut buf[carry..]).map_err(err)?;
        if n == 0 {
            if carry != 0 {
                return Err(UTF8.into());
            }
            break;
        }
        total += n as u64;
        let end = carry + n;
        digest.update(&buf[carry..end]);
        revision.update(&buf[carry..end]);
        let valid = match std::str::from_utf8(&buf[..end]) {
            Ok(s) => s,
            Err(e) if e.error_len().is_none() => {
                std::str::from_utf8(&buf[..e.valid_up_to()]).map_err(|_| UTF8)?
            }
            Err(_) => return Err(UTF8.into()),
        };
        for b in valid.bytes() {
            if b == 0 {
                return Err(UTF8.into());
            }
            if b == b'\n' {
                if crlf.is_some_and(|style| style != pending_cr) {
                    return Err(MIXED.into());
                }
                crlf = Some(pending_cr);
            } else if pending_cr {
                return Err(MIXED.into());
            }
            pending_cr = b == b'\r';
        }
        if keep {
            raw.push_str(valid);
        }
        // A partial UTF-8 code point has already contributed to both hashes.
        let consumed = valid.len();
        carry = end - consumed;
        buf.copy_within(consumed..end, 0);
    }
    if pending_cr {
        return Err(MIXED.into());
    }
    let after = file.metadata().map_err(err)?;
    if total != before.len()
        || total != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err(format!("Файл изменился при чтении · {path}"));
    }
    Ok(Some((
        Stamp {
            digest: digest.finalize().to_hex().to_string(),
            rev: revision.finalize().to_hex().to_string(),
            length,
        },
        raw,
    )))
}
