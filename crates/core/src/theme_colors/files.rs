use super::{MAX_BYTES, MAX_SOURCES};
use crate::file_paths::key;
use std::path::{Path, PathBuf};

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
            .is_none_or(|x| !x.eq_ignore_ascii_case("css"))
            || name.contains([':', '\\']) || name.chars().any(|c| {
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
        // Canonicalize only the parent. The final component must be opened
        // without following a link, even if it changed after the picker closed.
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let selected = parent.canonicalize().map_err(|_| READ_ERROR)?.join(name);
        if path
            .components()
            .chain(selected.components())
            .any(|p| p.as_os_str().eq_ignore_ascii_case(".obsidian"))
        {
            return Err(READ_ERROR);
        }
        let bytes = crate::access::external_bytes_limited(&selected, remaining as u64)
            .map_err(|_| READ_ERROR)?;
        let text = String::from_utf8(bytes).map_err(|_| READ_ERROR)?;
        if text.contains('\0') {
            return Err(READ_ERROR);
        }
        remaining = remaining.checked_sub(text.len()).ok_or(READ_ERROR)?;
        sources.push((name.to_owned(), text));
    }
    sources.sort_by_cached_key(|(name, _)| {
        (
            !name.eq_ignore_ascii_case("theme.css"),
            key(name).into_owned(),
        )
    });
    if sources
        .windows(2)
        .any(|pair| key(&pair[0].0) == key(&pair[1].0))
    {
        return Err(READ_ERROR);
    }
    Ok(sources)
}
