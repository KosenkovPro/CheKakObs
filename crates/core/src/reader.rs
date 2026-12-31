//! VaultReader is read-only. Editors and capture plans are separate write capabilities.
mod capture;
mod history;
mod moves;
mod recycle;
pub use history::NoteHistory;
pub use moves::{FileMove, MoveReview};
pub use recycle::RecycleNote;
mod base_catalog;
mod inventory;
mod unresolved;
pub use base_catalog::BaseCatalog;
pub use inventory::LocalInventory;
mod journal;
pub use journal::{DailyCreation, JournalCreation};
mod property;
use super::*;
pub use capture::NoteCapture;
pub use property::{PropertyEdit, PropertyOperation};
use same_file::Handle;
use std::{collections::BTreeMap, io::Read};

/// Explicit write capability confined to the folder opened by the launcher.
pub struct BodyEditor(VaultReader);

impl BodyEditor {
    pub fn open(root: &Path, reader: &VaultReader) -> Result<Self> {
        let writer = VaultReader::open(root)?;
        if writer.identity != reader.identity || writer.root != reader.root {
            return Err(UNAVAILABLE.into());
        }
        Ok(Self(writer))
    }

    pub fn apply(
        &mut self,
        edit: &proposal::Proposal,
        cancel: impl Fn() -> bool,
    ) -> Result<String> {
        let v = &mut self.0;
        let path = &edit.path;
        v.select(path)?;
        let (mut text, revision) = v.read(path)?;
        let range = edit.edit_range(path, &revision, &text)?;
        text.replace_range(range, &edit.after);
        v.check()?;
        if cancel() || text.starts_with('\u{feff}') {
            return Err(UNAVAILABLE.into());
        }
        v.index.save_checked(path, &revision, |old| {
            let data = encode(&text, old.starts_with('\u{feff}'), old.contains("\r\n"))?;
            if data.len() > LIMIT as usize || cancel() {
                return Err(UNAVAILABLE.into());
            }
            Ok(data)
        })
    }
}

pub(super) const LIMIT: u64 = 8 << 20;
const UNAVAILABLE: &str = "Заметка недоступна";
pub struct VaultReader {
    root: PathBuf,
    identity: Handle,
    index: Vault,
    search: SearchIndex,
}
#[cfg(windows)]
pub(crate) fn unique(file: &fs::File) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file stays open, and info is an initialized writable output buffer.
    unsafe {
        GetFileInformationByHandle(file.as_raw_handle(), &mut info) != 0 && info.nNumberOfLinks == 1
    }
}
#[cfg(unix)]
pub(crate) fn unique(file: &fs::File) -> bool {
    use std::os::unix::fs::MetadataExt;
    file.metadata().is_ok_and(|m| m.nlink() == 1)
}
#[cfg(not(any(windows, unix)))]
pub(crate) fn unique(_: &fs::File) -> bool {
    false
}

fn safe_name(path: &str) -> bool {
    path.len() <= 4096
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.contains(['\\', ':']))
}

fn verified_input(p: &Path, limit: u64) -> Result<fs::File> {
    let f = fs::File::open(p).map_err(err)?;
    if !unique(&f)
        || f.metadata().map_err(err)?.len() > limit
        || p.canonicalize().map_err(err)? != p
        || Handle::from_file(f.try_clone().map_err(err)?).map_err(err)?
            != Handle::from_path(p).map_err(err)?
    {
        return Err(UNAVAILABLE.into());
    }
    Ok(f)
}

impl Vault {
    pub(super) fn read_indexed_text(&self, path: PathBuf) -> Result<String> {
        if !self.restricted_inputs {
            return fs::read_to_string(path).map_err(err);
        }
        let mut raw = String::new();
        verified_input(&path, LIMIT)?
            .take(LIMIT + 1)
            .read_to_string(&mut raw)
            .map_err(err)?;
        if raw.len() as u64 > LIMIT {
            return Err(UNAVAILABLE.into());
        }
        Ok(raw)
    }
    pub(super) fn open_move_input(&self, path: &Path) -> Result<fs::File> {
        if self.restricted_inputs {
            verified_input(path, u64::MAX)
        } else {
            fs::File::open(path).map_err(err)
        }
    }
    pub(crate) fn open_indexed_input(&self, path: &str) -> Result<fs::File> {
        let p = self.checked_entry(path)?;
        if self.restricted_inputs {
            verified_input(&p, LIMIT)
        } else {
            fs::File::open(p).map_err(err)
        }
    }
}

impl VaultReader {
    pub fn open(root: &Path) -> Result<Self> {
        if !root.is_absolute()
            || root.parent().is_none()
            || root.components().any(|c| {
                matches!(c, std::path::Component::ParentDir)
                    || c.as_os_str().to_string_lossy().starts_with('.')
            })
        {
            return Err("Нужен абсолютный путь к отдельной папке".into());
        }
        #[cfg(windows)]
        if root
            .to_string_lossy()
            .replace('/', "\\")
            .starts_with("\\\\")
        {
            return Err("Укажите локальную папку".into());
        }
        let mut current = PathBuf::new();
        for part in root.components() {
            current.push(part);
            if let std::path::Component::Normal(_) = part {
                let m = current.symlink_metadata().map_err(err)?;
                if !m.is_dir() || m.is_symlink() {
                    return Err("Нельзя использовать ссылку".into());
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if m.file_attributes() & 0x400 != 0 {
                        return Err("Нельзя использовать точку повторного анализа".into());
                    }
                }
            }
        }
        let root = root.canonicalize().map_err(err)?;
        let identity = Handle::from_path(&root).map_err(err)?;
        Ok(Self {
            root,
            identity,
            index: Vault::default(),
            search: SearchIndex::default(),
        })
    }
    // Already validated local roots may have the extended Windows path prefix.
    // Keep the public path checks strict and verify the identity again here.
    fn for_plan(&self) -> Result<Self> {
        self.check()?;
        let identity = Handle::from_path(&self.root).map_err(err)?;
        if identity != self.identity {
            return Err(UNAVAILABLE.into());
        }
        Ok(Self {
            root: self.root.clone(),
            identity,
            index: Vault::default(),
            search: SearchIndex::default(),
        })
    }

    pub fn matches_vault(&self, vault: &Vault) -> bool {
        self.root == vault.root && self.check().is_ok()
    }
    fn check(&self) -> Result<()> {
        if Handle::from_path(&self.root).map_err(err)? != self.identity
            || self.root.canonicalize().map_err(err)? != self.root
        {
            return Err("Корень изменился".into());
        }
        Ok(())
    }
    /// Local profile order, including descendants of folded groups. No link resolution.
    pub fn bookmark_rows(&self) -> Result<Vec<crate::MarkRow>> {
        self.check()?;
        let vault = Vault {
            root: self.root.clone(),
            ..Vault::default()
        };
        let rows = vault.workspace()?.mark_rows();
        self.check()?;
        Ok(rows)
    }

    /// Index one exact relative path, without traversing unrelated subtrees.
    /// Walk directory entries rather than accepting case aliases or short names.
    pub fn select(&mut self, path: &str) -> Result<()> {
        self.check()?;
        let mut v = Vault {
            root: self.root.clone(),
            ..Vault::default()
        };
        v.validate_note_path(path)?;
        if path.len() > 4096 {
            return Err(UNAVAILABLE.into());
        }
        let mut dir = self.root.clone();
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            let entry = fs::read_dir(&dir)
                .map_err(err)?
                .find_map(|e| e.ok().filter(|e| e.file_name() == part))
                .ok_or(UNAVAILABLE)?;
            let kind = entry.file_type().map_err(err)?;
            if (parts.peek().is_some() && !kind.is_dir())
                || (parts.peek().is_none() && !kind.is_file())
                || kind.is_symlink()
            {
                return Err(UNAVAILABLE.into());
            }
            dir = entry.path();
            if dir.canonicalize().map_err(err)? != dir {
                return Err(UNAVAILABLE.into());
            }
        }
        self.check()?;
        v.paths.insert(path.to_owned());
        self.index = v;
        Ok(())
    }
    pub fn refresh(&mut self, cancel: impl Fn() -> bool) -> Result<()> {
        self.refresh_local(cancel, |_| ())
    }
    fn refresh_local<T>(
        &mut self,
        cancel: impl Fn() -> bool,
        extract: impl FnOnce(&mut Vault) -> T,
    ) -> Result<T> {
        self.check()?;
        let mut v = Vault::open(&self.root)?;
        if v.root != self.root {
            return Err("Корень изменился".into());
        }
        let paths = std::mem::take(&mut v.paths);
        for p in paths {
            if cancel() {
                return Err("Отменено".into());
            }
            if v.validate_note_path(&p).is_ok() && p.len() <= 4096 {
                v.paths.insert(p);
            }
        }
        self.check()?;
        // MCP grants access to Markdown notes only, including name-only filters.
        let attachments = extract(&mut v);
        v.assets.clear();
        v.canvases.clear();
        v.other_files.clear();
        v.bases.clear();
        self.index = v;
        Ok(attachments)
    }
    fn file(&self, path: &str) -> Result<fs::File> {
        let p = self.index.checked(path)?;
        let f = verified_input(&p, LIMIT)?;
        self.check()?;
        Ok(f)
    }
    /// Resolve within the Markdown index. Never return an unchecked file.
    pub fn note_links(&self, source: &str) -> Result<BTreeMap<String, usize>> {
        let (body, _) = self.read(source)?;
        let mut targets = BTreeMap::new();
        for (_, _, raw) in crate::defined_links::occurrences(&body) {
            if let Some(target) = self.index.resolve(source, raw)
                && target != source
                && (targets.contains_key(&target) || self.file(&target).is_ok())
            {
                *targets.entry(target).or_default() += 1;
            }
        }
        Ok(targets)
    }

    /// Report note names only. Do not query the filesystem for missing destinations.
    pub fn unresolved_notes(&self, source: &str) -> Result<BTreeMap<String, usize>> {
        let (body, _) = self.read(source)?;
        let mut missing = BTreeMap::new();
        for (_, _, raw) in crate::defined_links::occurrences(&body) {
            let path = crate::references::path_part(raw);
            let Ok(path) = percent_encoding::percent_decode_str(path).decode_utf8() else {
                continue;
            };
            let leaf = path.rsplit('/').next().unwrap_or_default();
            if leaf.is_empty()
                || path.starts_with('/')
                || path.contains([':', '?', '\\', '#', '|'])
                || path.chars().any(char::is_control)
                || (leaf.contains('.') && !leaf.to_ascii_lowercase().ends_with(".md"))
                || self.index.resolve(source, raw).is_some()
            {
                continue;
            }
            *missing.entry(path.into_owned()).or_default() += 1;
        }
        Ok(missing)
    }

    pub fn resolve_note(&self, name: &str) -> Result<String> {
        let (path, fragment) = self.index.launch_target(name, false)?;
        if !fragment.is_empty() {
            return Err("Для чтения укажите заметку без заголовка или блока".into());
        }
        Ok(path)
    }
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.index
            .paths
            .iter()
            .map(String::as_str)
            .filter(|p| self.file(p).is_ok())
    }
    fn read_raw(&self, path: &str) -> Result<String> {
        let mut text = String::new();
        let file = self.file(path)?;
        if file
            .take(LIMIT + 1)
            .read_to_string(&mut text)
            .map_err(err)?
            > LIMIT as usize
            || text.contains('\0')
        {
            return Err(UNAVAILABLE.into());
        }
        Ok(text)
    }
    pub fn read(&self, path: &str) -> Result<(String, String)> {
        let text = self.read_raw(path)?;
        let rev = self.index.revision(path, text.as_bytes());
        let body = text
            .strip_prefix('\u{feff}')
            .unwrap_or(&text)
            .replace("\r\n", "\n");
        if body.contains('\r')
            || text.contains("\r\n") && text.matches("\r\n").count() != text.matches('\n').count()
        {
            return Err(UNAVAILABLE.into());
        }
        Ok((body, rev))
    }
    pub fn search(
        &self,
        query: &str,
        offset: usize,
        case: bool,
        cancel: impl Fn() -> bool,
    ) -> Results {
        self.search_ordered(query, offset, case, None, cancel)
    }

    pub fn search_ordered(
        &self,
        query: &str,
        offset: usize,
        case: bool,
        order: Option<SearchOrder>,
        cancel: impl Fn() -> bool,
    ) -> Results {
        self.search.run(
            &self.index,
            SearchRequest {
                order,
                ..SearchRequest::new(query, offset, case)
            },
            cancel,
            |_| {},
            |path, _| self.read(path).ok().map(|(text, _)| text.into()),
        )
    }
}
