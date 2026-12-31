use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DraftDiskState {
    Same,
    Different,
    NotIndexed,
    Unavailable,
}

#[derive(Default, Debug)]
pub struct DraftReport {
    pub staging_folders: usize,
    /// Subset of attention(), never added to it a second time.
    pub interrupted: usize,
    pub different: usize,
    pub not_indexed: usize,
    pub unavailable: usize,
    pub skipped: usize,
}

impl DraftReport {
    pub fn attention(&self) -> usize {
        self.different + self.not_indexed + self.unavailable
    }
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftComparison {
    pub draft_format: String,
    pub disk_format: String,
    pub first_byte: Option<usize>,
    pub first_line: Option<usize>,
    pub same_bytes: bool,
}

fn format_label(raw: &str) -> String {
    let bom = if raw.starts_with('\u{feff}') {
        "UTF-8 BOM"
    } else {
        "UTF-8"
    };
    let crlf = raw.matches("\r\n").count();
    let eol = match (
        raw.matches('\r').count() > crlf,
        raw.matches('\n').count() > crlf,
        crlf > 0,
    ) {
        (false, false, false) => return bom.into(),
        (false, false, true) => "CRLF",
        (false, true, false) => "LF",
        (true, false, false) => "CR",
        _ => "CR/LF mix",
    };
    format!("{bom} · {eol}")
}

impl Vault {
    pub(super) fn compare_draft(
        &self,
        path: &str,
        raw: &str,
        text: &str,
    ) -> Option<DraftComparison> {
        use std::io::Read;
        const LIMIT: u64 = 32 * 1024 * 1024;
        if !self.contains_note(path) || self.missing.contains(path) {
            return None;
        }
        let file = self.open_move_input(&self.checked(path).ok()?).ok()?;
        if file.metadata().ok()?.len() > LIMIT {
            return None;
        }
        let mut disk = String::new();
        file.take(LIMIT + 1).read_to_string(&mut disk).ok()?;
        if disk.len() as u64 > LIMIT || disk.contains('\0') {
            return None;
        }
        let normalized = disk
            .strip_prefix('\u{feff}')
            .unwrap_or(&disk)
            .replace("\r\n", "\n");
        let first_byte = (normalized != text).then(|| {
            let at = text
                .bytes()
                .zip(normalized.bytes())
                .take_while(|(a, b)| a == b)
                .count();
            text.floor_char_boundary(at)
        });
        Some(DraftComparison {
            draft_format: format_label(raw),
            disk_format: format_label(&disk),
            first_byte,
            first_line: first_byte.map(|at| text[..at].matches('\n').count() + 1),
            same_bytes: raw == disk,
        })
    }

    /// Compare the encoded bytes, including BOM and newlines. A draft can
    /// contain an obsolete path. Never use it to probe outside the index.
    pub fn draft_disk_states(
        &self,
        rows: &[Snapshot],
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<DraftDiskState>> {
        let mut revisions = HashMap::new();
        let mut states = Vec::with_capacity(rows.len());
        for row in rows {
            if cancelled() {
                return Err("Загрузка отменена".into());
            }
            let state = if !row.draft || row.rev.is_none() {
                DraftDiskState::Unavailable
            } else if !self.contains_note(&row.path) || self.missing.contains(&row.path) {
                DraftDiskState::NotIndexed
            } else {
                match revisions
                    .entry(row.path.as_str())
                    .or_insert_with(|| self.indexed_revision(&row.path).ok())
                {
                    Some(rev) if Some(rev.as_str()) == row.rev.as_deref() => DraftDiskState::Same,
                    Some(_) => DraftDiskState::Different,
                    None => DraftDiskState::Unavailable,
                }
            };
            states.push(state);
        }
        Ok(states)
    }

    /// Keep automatic startup work bounded per recovery record. Larger
    /// records stay available to the explicit full recovery browser.
    pub fn startup_drafts(&self, cancelled: impl Fn() -> bool) -> Result<DraftReport> {
        let listing = self.scan_drafts(None, HistoryQuery::All, &cancelled, 32 * 1024 * 1024)?;
        let mut report = DraftReport {
            skipped: listing.skipped,
            ..Default::default()
        };
        // The vault walk already saw the hidden directory names. Recheck
        // only those candidates, without enumerating their contents.
        if !self.restricted_inputs {
            for path in self.staging_candidates.iter() {
                if cancelled() {
                    return Err("Поиск отменён".into());
                }
                if self.replacement_directory(path).is_ok() {
                    report.staging_folders += 1;
                }
            }
        }
        let states = self.draft_disk_states(&listing.entries, cancelled)?;
        for (row, state) in listing.entries.iter().zip(states) {
            if state != DraftDiskState::Same && row.interrupted() {
                report.interrupted += 1;
            }
            match state {
                DraftDiskState::Same => {}
                DraftDiskState::Different => report.different += 1,
                DraftDiskState::NotIndexed => report.not_indexed += 1,
                DraftDiskState::Unavailable => report.unavailable += 1,
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_reports_only_unconfirmed_versions_and_never_recreates_notes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.md");
        let raw = "\u{feff}---\r\nid: 007\r\n---\r\n";
        fs::write(&path, raw).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let format = v
            .compare_draft("A.md", "---\nid: 007\n---\n", "---\nid: 007\n---\n")
            .unwrap();
        assert!(!format.same_bytes);
        assert_eq!(format.first_byte, None);
        assert_eq!(format.disk_format, "UTF-8 BOM · CRLF");
        let short = v.compare_draft("A.md", "---\nid:", "---\nid:").unwrap();
        assert_eq!((short.first_byte, short.first_line), (Some(7), Some(2)));
        let mut same = None;
        let mut other = None;
        v.checkpoint("A.md", raw, &mut same).unwrap();
        assert_eq!(v.startup_drafts(|| false).unwrap().attention(), 0);
        v.checkpoint("A.md", "---\nid: 007\n---\n", &mut other)
            .unwrap();
        let report = v.startup_drafts(|| false).unwrap();
        assert_eq!((report.different, report.attention()), (1, 1));
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        fs::remove_file(&path).unwrap();
        assert_eq!(v.startup_drafts(|| false).unwrap().unavailable, 2);
        let reopened = Vault::open(dir.path()).unwrap();
        assert_eq!(reopened.startup_drafts(|| false).unwrap().not_indexed, 2);
        assert!(reopened.startup_drafts(|| true).is_err());
        assert!(!path.exists());
        same.unwrap().clear().unwrap();
        other.unwrap().clear().unwrap();
    }
}
