use super::{MAX_BYTES, MAX_SOURCES};
use std::{io::Read, path::PathBuf};

pub const READ_ERROR: &str = "Invalid CSS files";

/// Only explicit picker selections. Never resolve @import, URLs or companion
/// manifests. Return display names instead of exposing local paths in reviews.
pub fn read_files(paths: Vec<PathBuf>) -> Result<Vec<(String, String)>, &'static str> {
    if !(1..=MAX_SOURCES).contains(&paths.len()) {
        return Err(READ_ERROR);
    }
    let mut remaining = MAX_BYTES;
    let mut sources = Vec::new();
    for path in paths {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(READ_ERROR)?;
        if path
            .extension()
            .is_none_or(|x| !x.eq_ignore_ascii_case("css")) || name.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{2028}'|'\u{2029}')
        }) {
            return Err(READ_ERROR);
        }
        let meta = path.symlink_metadata().map_err(|_| READ_ERROR)?;
        if !meta.is_file() || meta.len() > remaining as u64 {
            return Err(READ_ERROR);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(READ_ERROR);
            }
        }
        let mut text = String::new();
        std::fs::File::open(&path)
            .map_err(|_| READ_ERROR)?
            .take(remaining as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|_| READ_ERROR)?;
        if text.contains('\0') {
            return Err(READ_ERROR);
        }
        remaining = remaining.checked_sub(text.len()).ok_or(READ_ERROR)?;
        sources.push((name.to_owned(), text));
    }
    sources.sort_by_cached_key(|(name, _)| {
        (!name.eq_ignore_ascii_case("theme.css"), name.to_lowercase())
    });
    if sources
        .windows(2)
        .any(|pair| pair[0].0.to_lowercase() == pair[1].0.to_lowercase())
    {
        return Err(READ_ERROR);
    }
    Ok(sources)
}
