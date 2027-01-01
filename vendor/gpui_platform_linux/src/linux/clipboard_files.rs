//! Decode only explicit file offers, never plain clipboard text.
use gpui::{ClipboardEntry, ClipboardItem, ExternalPaths};
use smallvec::SmallVec;

pub(super) fn decode(bytes: &[u8], gnome: bool) -> Option<ClipboardItem> {
    if bytes.len() > 1024 * 1024 {
        return None;
    }
    let mut paths = SmallVec::new();
    let mut lines = std::str::from_utf8(bytes).ok()?.lines();
    // Import a copy even for cut offers. Never remove the original.
    if gnome && !matches!(lines.next(), Some("copy" | "cut")) {
        return None;
    }
    for line in lines {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Reject the whole offer if it mixes local files and remote URLs.
        if line.chars().any(char::is_control) || !line.starts_with("file://") {
            return None;
        }
        let uri = url::Url::parse(line).ok()?;
        if uri.host_str().is_some() || uri.query().is_some() || uri.fragment().is_some() {
            return None;
        }
        let path = uri.to_file_path().ok()?;
        if !path.is_absolute() {
            return None;
        }
        paths.push(path);
    }
    if paths.is_empty() {
        return None;
    }
    Some(ClipboardItem {
        entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(paths))],
    })
}
