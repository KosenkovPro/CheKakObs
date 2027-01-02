//! VaultReader is read-only. Editors and capture plans are separate write capabilities.
mod capture;
mod history;
mod moves;
mod recycle;
mod snippet_preview;
mod themes;
pub use history::NoteHistory;
pub use moves::{FileMove, LinkPreference, MoveProfile, MoveReview};
pub use recycle::RecycleNote;
pub use themes::ThemeChange;
mod base_catalog;
mod inventory;
mod unresolved;
pub use base_catalog::{BaseCatalog, BaseItem};
pub use inventory::{LocalInventory, LocalSearch};
mod journal;
pub use journal::{DailyCreation, JournalCreation};
mod property;
use super::*;
pub use capture::NoteCapture;
pub use property::{PropertyEdit, PropertyOperation};
use same_file::Handle;
use std::{collections::BTreeMap, io::Read};

impl crate::pair::SyncState {
    /// Only the separate profile setting is changed. No vault scan or transfer.
    pub fn for_reader(reader: &VaultReader, paused: Option<bool>) -> Result<Self> {
        reader.check()?;
        let vault = Vault {
            root: reader.root.clone(),
            ..Vault::default()
        };
        let before = vault.sync_state()?;
        reader.check()?;
        match paused {
            Some(value) => vault.set_sync_paused(before, value),
            None => Ok(before),
        }
    }
}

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

pub(crate) fn safe_name(path: &str) -> bool {
    path.len() <= 4096
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.contains(['\\', ':']))
}

fn verified_input(p: &Path, limit: u64) -> Result<fs::File> {
    let f = crate::access::external_input(p).map_err(|_| UNAVAILABLE.to_owned())?;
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
            // Opening and reloading must agree about in-progress external writes.
            return String::from_utf8(crate::access::external_bytes(&path)?).map_err(err);
        }
        let file = verified_input(&path, LIMIT)?;
        let bytes = crate::access::read_stable_bytes(&path, file, LIMIT, UNAVAILABLE)?;
        String::from_utf8(bytes).map_err(err)
    }
    pub(super) fn open_move_input(&self, path: &Path) -> Result<fs::File> {
        if self.restricted_inputs {
            verified_input(path, u64::MAX)
        } else {
            crate::access::external_input(path)
        }
    }
    pub(super) fn structured_bytes(
        &self,
        path: &str,
        limit: u64,
        message: &str,
    ) -> Result<Vec<u8>> {
        let p = self.checked_entry(path)?;
        let file = if self.restricted_inputs {
            verified_input(&p, LIMIT)?
        } else {
            crate::access::external_input(&p)?
        };
        crate::access::read_stable_bytes(&p, file, limit, message)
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
    pub fn local_root(&self) -> Result<String> {
        self.check()?;
        let path = self
            .root
            .to_str()
            .filter(|s| !s.chars().any(char::is_control))
            .ok_or("Неподдерживаемый путь хранилища")?;
        #[cfg(windows)]
        {
            if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
                return Ok(format!(r"\\{unc}"));
            }
            return Ok(path.strip_prefix(r"\\?\").unwrap_or(path).to_owned());
        }
        #[cfg(not(windows))]
        Ok(path.to_owned())
    }
    fn profile_owner(&self) -> Result<Vault> {
        self.check()?;
        Ok(Vault {
            root: self.root.clone(),
            ..Vault::default()
        })
    }
    /// Inspect pending edits without exposing note values or the journal's undo data.
    pub fn property_recovery_status(&mut self) -> Result<Vec<(&'static str, String, String)>> {
        let owner = self.profile_owner()?;
        if owner.pending_property_rename()?.is_none() && !owner.pending_base_range()? {
            self.check()?;
            return Ok(Vec::new());
        }
        self.refresh(|| false)?;
        let mut rows = Vec::new();
        if let Some(plan) = self.index.pending_property_rename()? {
            for (path, state) in plan.recovery_states(&self.index, &|| false)? {
                rows.push(("properties", path, state.to_owned()));
            }
        }
        if self.index.pending_base_range()? {
            let plan = self.index.plan_range_recovery(true)?;
            if let Some((_, _, states)) = plan.recovery_info() {
                for (path, state, _) in states {
                    rows.push(("bases", path.clone(), state.clone()));
                }
            }
        }
        self.check()?;
        Ok(rows)
    }

    pub fn published_site(&self) -> Result<Option<crate::publish::PublishedSite>> {
        let site = self.profile_owner()?.published_site()?;
        self.check()?;
        Ok(site)
    }

    pub fn publication_changes(&mut self) -> Result<Vec<crate::publish::PublicationChange>> {
        let changes = self.refresh_local(
            || false,
            |v| {
                v.restricted_inputs = true;
                v.publication_changes()
            },
        )??;
        self.check()?;
        Ok(changes)
    }

    pub fn saved_appearance(&self) -> Result<crate::Appearance> {
        let settings = self.profile_owner()?.appearance()?;
        self.check()?;
        Ok(settings)
    }
    pub fn saved_auto_links(&self) -> Result<bool> {
        let value = self.profile_owner()?.auto_links()?;
        self.check()?;
        Ok(value)
    }

    pub fn saved_workspace(&self) -> Result<crate::Workspace> {
        let settings = self.profile_owner()?.workspace()?;
        self.check()?;
        Ok(settings)
    }
    pub fn local_layouts(&self) -> Result<crate::Layouts> {
        let layouts = self.profile_owner()?.layouts()?;
        self.check()?;
        Ok(layouts)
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
        let file = self.file(path)?;
        let bytes =
            crate::access::read_stable_bytes(&self.index.checked(path)?, file, LIMIT, UNAVAILABLE)
                .map_err(|_| UNAVAILABLE.to_owned())?;
        self.check()?;
        let text = String::from_utf8(bytes).map_err(|_| UNAVAILABLE.to_owned())?;
        if text.contains('\0') {
            return Err(UNAVAILABLE.into());
        }
        Ok(text)
    }
    pub fn read(&self, path: &str) -> Result<(String, String)> {
        let text = self.read_raw(path)?;
        let rev = self.index.revision(path, text.as_bytes());
        Ok((Self::normalize_text(&text)?, rev))
    }

    fn normalize_text(text: &str) -> Result<String> {
        let body = text
            .strip_prefix('\u{feff}')
            .unwrap_or(&text)
            .replace("\r\n", "\n");
        if body.contains('\r')
            || text.contains("\r\n") && text.matches("\r\n").count() != text.matches('\n').count()
        {
            return Err(UNAVAILABLE.into());
        }
        Ok(body)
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

/// The reader itself never writes. This separate capability only commits an
/// explicitly reviewed change to an existing local snippet.
pub struct SnippetChange {
    from: usize,
    to: usize,
    enabled: bool,
    previous: crate::Appearance,
    next: crate::Appearance,
    token: String,
    owner: PathBuf,
}
impl SnippetChange {
    pub fn review(reader: &VaultReader, name: &str, enabled: bool) -> Result<Self> {
        use crate::theme_colors::snippets::Action;
        Self::prepare(
            reader,
            name,
            if enabled {
                Action::Enable
            } else {
                Action::Disable
            },
        )
    }

    pub fn move_review(reader: &VaultReader, name: &str, earlier: bool) -> Result<Self> {
        use crate::theme_colors::snippets::Action;
        Self::prepare(
            reader,
            name,
            if earlier {
                Action::Earlier
            } else {
                Action::Later
            },
        )
    }

    fn prepare(
        reader: &VaultReader,
        name: &str,
        action: crate::theme_colors::snippets::Action,
    ) -> Result<Self> {
        use crate::theme_colors::{CALLOUT_LIMIT, snippets::Action};
        let previous = reader.saved_appearance()?;
        let old = previous.css_snippets.as_ref().ok_or("Нет CSS-фрагментов")?;
        let (index, (_, current, _)) = old
            .rows()
            .enumerate()
            .find(|(_, row)| row.0 == name)
            .ok_or("Нет CSS-фрагмента с таким именем")?;
        match action {
            Action::Enable | Action::Disable if current == matches!(action, Action::Enable) => {
                return Err("Фрагмент уже в указанном состоянии".into());
            }
            Action::Earlier if index == 0 => return Err("Фрагмент уже первый".into()),
            Action::Later if index + 1 == old.rows().len() => {
                return Err("Фрагмент уже последний".into());
            }
            Action::Remove => return Err("Удаление фрагмента через CLI не поддерживается".into()),
            _ => {}
        }
        let set = old
            .change(index, action)?
            .ok_or("Не удалось изменить CSS")?;
        let (to, (_, enabled, _)) = set
            .rows()
            .enumerate()
            .find(|(_, row)| row.0 == name)
            .ok_or("Фрагмент не найден")?;
        let colors = previous.themes.resolve_snippets(&set)?.colors;
        if colors.selector_count() > CALLOUT_LIMIT {
            return Err("Слишком много селекторов выносок".into());
        }
        let mut next = previous.clone();
        next.theme_colors = colors;
        next.css_snippets = Some(set);
        let token = hash(
            &serde_json::to_vec(&(
                "css-edit",
                reader.local_root()?,
                name,
                action,
                &previous,
                &next,
            ))
            .map_err(err)?,
        );
        Ok(Self {
            from: index,
            to,
            enabled,
            previous,
            next,
            token,
            owner: reader.root.clone(),
        })
    }
    pub fn positions(&self) -> (usize, usize, bool) {
        (self.from, self.to, self.enabled)
    }
    pub fn changes(&self) -> Vec<serde_json::Value> {
        snippet_preview::palette_changes(&self.previous.theme_colors, &self.next.theme_colors)
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    pub fn apply(self, reader: &VaultReader, confirmation: &str) -> Result<()> {
        if self.owner != reader.root || confirmation != self.token {
            return Err("Настройки изменились или код не совпадает. Повторите просмотр".into());
        }
        reader
            .profile_owner()?
            .save_appearance(&self.previous, &self.next)
    }
}
