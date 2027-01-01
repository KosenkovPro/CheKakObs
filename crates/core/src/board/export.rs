use super::{Result, Vault, err};
use std::{
    io::{Read, Seek},
    path::Path,
};

impl Vault {
    /// Save a rendered snapshot without replacing any user file or editing the Canvas.
    pub fn export_canvas_image(
        &self,
        path: &str,
        revision: &str,
        file: &Path,
        png: bool,
        bytes: &[u8],
    ) -> Result<()> {
        let (ext, signature): (&str, &[u8]) = if png {
            ("png", b"\x89PNG\r\n\x1a\n")
        } else {
            ("svg", b"<svg ")
        };
        let protected = |p: &Path| {
            p.components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case(".obsidian"))
        };
        if !bytes.starts_with(signature)
            || !file.is_absolute()
            || protected(file)
            || !file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            return Err(format!("Choose a new .{ext} file"));
        }
        let name = file
            .file_name()
            .filter(|n| !n.to_string_lossy().contains(':'))
            .ok_or("Invalid image name")?;
        let parent = file
            .parent()
            .ok_or("Missing export folder")?
            .canonicalize()
            .map_err(err)?;
        let root = self.root.canonicalize().map_err(err)?;
        if protected(&parent)
            || parent.starts_with(&root)
            || parent
                .ancestors()
                .any(|dir| same_file::is_same_file(dir, &root).unwrap_or(true))
        {
            return Err("Choose a folder outside the vault".into());
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&parent).map_err(err)?;
        crate::write_bytes(&mut tmp, bytes)?;
        crate::sync_file(tmp.as_file())?;
        tmp.rewind().map_err(err)?;
        let mut buf = [0; 16384];
        for chunk in bytes.chunks(buf.len()) {
            tmp.read_exact(&mut buf[..chunk.len()]).map_err(err)?;
            if &buf[..chunk.len()] != chunk {
                return Err("Image verification failed".into());
            }
        }
        if !self.board_revision_matches(path, revision) {
            return Err("Canvas changed".into());
        }
        tmp.persist_noclobber(parent.join(name))
            .map_err(|e| err(e.error))?;
        Ok(())
    }
}
