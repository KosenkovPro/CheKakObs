//! Inspect track metadata only. Never scan compressed packets for signatures.
use std::io::{BufReader, Read, Seek, SeekFrom};

use crate::{Result, Vault};

pub fn mixed_container(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, s)| s.eq_ignore_ascii_case("webm") || s.eq_ignore_ascii_case("3gp"))
}

impl Vault {
    pub fn has_video_track(&self, path: &str) -> Result<bool> {
        if !mixed_container(path) {
            return Ok(self.local_media(path) == Some(crate::LocalMedia::Video));
        }
        let (file, mime) = self.video_source(path)?;
        let length = file.metadata().map_err(crate::err)?.len();
        let mut reader = BufReader::new(file);
        let mut budget = 4096;
        let found = if mime == "video/webm" {
            webm(&mut reader, 0, length, 0, &mut budget)
        } else {
            iso(&mut reader, 0, length, 0, &mut budget)
        };
        // Unrecognized containers retain the existing audio decoder fallback.
        Ok(found.unwrap_or(false))
    }
}

fn bytes<const N: usize>(reader: &mut impl Read) -> Option<[u8; N]> {
    let mut buffer = [0; N];
    reader.read_exact(&mut buffer).ok()?;
    Some(buffer)
}

fn iso(
    reader: &mut (impl Read + Seek),
    mut pos: u64,
    end: u64,
    depth: usize,
    budget: &mut usize,
) -> Option<bool> {
    let kinds = [b"moov", b"trak", b"mdia", b"hdlr"];
    while pos < end {
        *budget = budget.checked_sub(1)?;
        reader.seek(SeekFrom::Start(pos)).ok()?;
        let size = u32::from_be_bytes(bytes(reader)?);
        let kind = bytes::<4>(reader)?;
        let (size, header) = match size {
            0 => (end - pos, 8),
            1 => (u64::from_be_bytes(bytes(reader)?), 16),
            n => (u64::from(n), 8),
        };
        if size < header || size > end - pos {
            return None;
        }
        if &kind == kinds[depth] {
            if depth == 3 {
                // FullBox flags and pre_defined precede the handler type.
                if size < header + 12 {
                    return None;
                }
                let _ = bytes::<8>(reader)?;
                if &bytes::<4>(reader)? == b"vide" {
                    return Some(true);
                }
            } else if iso(reader, pos + header, pos + size, depth + 1, budget)? {
                return Some(true);
            }
        }
        pos += size;
    }
    Some(false)
}

fn vint(reader: &mut impl Read, id: bool) -> Option<(u64, u64, bool)> {
    let first = bytes::<1>(reader)?[0];
    let len = first.leading_zeros() + 1;
    if len > 8 || id && len > 4 {
        return None;
    }
    let mut n = u64::from(if id {
        first
    } else {
        first & (0xffu16 >> len) as u8
    });
    for _ in 1..len {
        n = (n << 8) | u64::from(bytes::<1>(reader)?[0]);
    }
    Some((n, len.into(), !id && n == (1u64 << (7 * len)) - 1))
}

fn webm(
    reader: &mut (impl Read + Seek),
    mut pos: u64,
    end: u64,
    depth: usize,
    budget: &mut usize,
) -> Option<bool> {
    // Segment / Tracks / TrackEntry / TrackType.
    let kinds = [0x18538067, 0x1654ae6b, 0xae, 0x83];
    while pos < end {
        *budget = budget.checked_sub(1)?;
        reader.seek(SeekFrom::Start(pos)).ok()?;
        let (id, ilen, _) = vint(reader, true)?;
        let (size, slen, unknown) = vint(reader, false)?;
        let start = pos.checked_add(ilen + slen)?;
        let limit = if unknown && id == kinds[0] {
            end
        } else if unknown {
            return None;
        } else {
            start.checked_add(size)?
        };
        if limit > end || start > limit {
            return None;
        }
        if id == kinds[depth] {
            if depth == 3 {
                if !(1..=8).contains(&size) {
                    return None;
                }
                let mut value = [0; 8];
                reader.read_exact(&mut value[8 - size as usize..]).ok()?;
                if u64::from_be_bytes(value) == 1 {
                    return Some(true);
                }
            } else if webm(reader, start, limit, depth + 1, budget)? {
                return Some(true);
            }
            if depth == 1 {
                return Some(false);
            }
        }
        pos = limit;
    }
    Some(false)
}
