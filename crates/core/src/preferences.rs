use super::*;
use serde::{Deserialize, de::DeserializeOwned};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    pub light: bool,
    pub font: u8,
    pub mono: bool,
    pub ribbon: bool,
    pub status: bool,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            light: false,
            font: 16,
            mono: false,
            ribbon: true,
            status: true,
        }
    }
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Workspace {
    pub retention: crate::Retention,
    pub search: SearchPreferences,
    pub links: LinkFormat,
    pub journal: Journal,
    pub recovery_enabled: bool,
    pub files_enabled: bool,
    pub search_enabled: bool,
    pub outgoing: bool,
    pub backlinks: bool,
    pub document_backlinks: bool,
    pub quick_switcher: bool,
    pub workspaces: bool,
    pub graph: bool,
    pub composer: bool,
    pub slides: bool,
    pub web: bool,
    pub recorder: bool,
    pub publish: bool,
    pub pairing: bool,
    pub extract_replacement: Replacement,
    pub slash: bool,
    pub palette: bool,
    pub pinned_commands: Vec<String>,
    pub recent_commands: Vec<String>,
    pub hotkeys: std::collections::BTreeMap<String, Vec<String>>,
    pub live: bool,
    pub numbers: bool,
    pub wrap: bool,
    pub indent: u8,
    pub hard_tabs: bool,
    pub readable: bool,
    pub header: bool,
    pub bases: bool,
    pub canvas: bool,
    pub words: bool,
    pub tags: bool,
    pub outline: bool,
    pub bookmarks_enabled: bool,
    pub page_preview: bool,
    pub preview_ctrl: bool,
    pub footnotes: bool,
    pub properties: bool,
    pub bookmarks: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub targets: BTreeSet<Bookmark>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mark_order: Vec<MarkRow>,
}
impl Default for Workspace {
    fn default() -> Self {
        Self {
            retention: Default::default(),
            journal: Journal::default(),
            search: SearchPreferences::default(),
            links: Default::default(),
            recovery_enabled: true,
            files_enabled: true,
            search_enabled: true,
            outgoing: true,
            backlinks: true,
            document_backlinks: false,
            quick_switcher: true,
            workspaces: true,
            graph: true,
            composer: true,
            slides: true,
            web: true,
            recorder: true,
            publish: true,
            pairing: true,
            extract_replacement: Replacement::Link,
            slash: true,
            palette: true,
            pinned_commands: vec![],
            recent_commands: vec![],
            hotkeys: Default::default(),
            live: true,
            numbers: false,
            wrap: true,
            indent: 4,
            hard_tabs: false,
            readable: true,
            header: true,
            bases: true,
            canvas: true,
            words: true,
            tags: true,
            outline: true,
            bookmarks_enabled: true,
            page_preview: true,
            preview_ctrl: false,
            footnotes: true,
            properties: true,
            bookmarks: Default::default(),
            targets: Default::default(),
            mark_order: Vec::new(),
        }
    }
}
pub(super) fn read<T: Default + DeserializeOwned>(dir: &Path) -> Result<T> {
    let file = dir.join("settings.json");
    match file.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Ok(meta) if meta.is_file() => {
            serde_json::from_slice(&fs::read(file).map_err(err)?).map_err(err)
        }
        _ => Err("Файл настроек недоступен".into()),
    }
}
pub(super) fn store<T: Default + DeserializeOwned + Serialize + PartialEq>(
    dir: &Path,
    old: &T,
    next: &T,
) -> Result<()> {
    let _guard = Vault::writer(dir)?;
    let check = || {
        if read::<T>(dir)? == *old {
            Ok(())
        } else {
            Err("Настройки изменились в другом окне".to_string())
        }
    };
    check()?;
    let data = serde_json::to_vec_pretty(next).map_err(err)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    write_bytes(&mut tmp, &data)?;
    sync_file(tmp.as_file())?;
    if fs::read(tmp.path()).map_err(err)? != data {
        return Err("Ошибка записи настроек".into());
    }
    check()?;
    tmp.persist(dir.join("settings.json")).map_err(err)?;
    Ok(())
}
impl Vault {
    fn appearance_dir(&self) -> Result<PathBuf> {
        self.state_dir("appearance", Path::new("desktop"))
    }
    pub fn appearance(&self) -> Result<Appearance> {
        let a: Appearance = read(&self.appearance_dir()?)?;
        if !(10..=32).contains(&a.font) {
            return Err("Размер текста вне диапазона".into());
        }
        Ok(a)
    }
    pub fn save_appearance(&self, old: &Appearance, next: &Appearance) -> Result<()> {
        if !(10..=32).contains(&next.font) {
            return Err("Размер текста вне диапазона".into());
        }
        store(&self.appearance_dir()?, old, next)
    }
    // Read the current policy even for a writer opened before a settings change
    // (MCP, a detached client or a second Vault). Ignore unrelated fields and
    // keep the default backup when no explicit opt-out can be read.
    pub(super) fn snapshots_enabled(&self) -> bool {
        #[derive(Default, Deserialize)]
        struct Policy {
            recovery_enabled: Option<bool>,
        }
        self.state_dir("workspace", &self.root)
            .and_then(|dir| read::<Policy>(&dir))
            .ok()
            .and_then(|p| p.recovery_enabled)
            .unwrap_or(true)
    }
    pub fn workspace(&self) -> Result<Workspace> {
        if self.root.as_os_str().is_empty() {
            return Ok(Workspace::default());
        }
        let w: Workspace = read(&self.state_dir("workspace", &self.root)?)?;
        if !(1..=8).contains(&w.indent) {
            return Err("Неверная ширина табуляции".into());
        }
        w.check_marks()?;
        Ok(w)
    }
    pub fn save_workspace(&self, old: &Workspace, next: &Workspace) -> Result<()> {
        if !(1..=8).contains(&next.indent) {
            return Err("Неверная ширина табуляции".into());
        }
        next.check_marks()?;
        for target in &next.targets {
            if let Bookmark::Link(link) = target
                && web::address(link)? != *link
            {
                return Err("Проверьте адрес закладки".into());
            }
        }
        store(&self.state_dir("workspace", &self.root)?, old, next)
    }
    pub fn document_path(&self, path: &str) -> Result<PathBuf> {
        self.checked(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_module_settings_preserve_legacy_commands() {
        let w: Workspace = serde_json::from_str(r#"{"live":false,"palette":false}"#).unwrap();
        assert!(w.recovery_enabled);
        assert!(w.files_enabled && w.search_enabled);
        assert!(w.outgoing && w.backlinks);
        assert!(w.quick_switcher && w.workspaces && w.graph);
        assert!(!w.live && !w.palette);
    }
    #[test]
    fn separate_settings_and_stale_writer() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let v = Vault::open(a.path()).unwrap();
        let other = Vault::open(b.path()).unwrap();
        assert_eq!(v.appearance_dir(), other.appearance_dir());
        let old = v.workspace().unwrap();
        assert_eq!(a.path().read_dir().unwrap().count(), 0);
        let mut next = old.clone();
        assert_eq!(old.retention, crate::Retention::Unlimited);
        next.retention = crate::Retention::Month;
        next.live = false;
        next.numbers = true;
        next.hotkeys
            .insert("quick".into(), vec!["Ctrl+K".into(), "F6".into()]);
        next.hotkeys.insert("rename".into(), vec![]);
        next.bookmarks.insert("A.md".into());
        v.save_workspace(&old, &next).unwrap();
        assert_eq!(Vault::open(a.path()).unwrap().workspace().unwrap(), next);
        assert_eq!(other.workspace().unwrap(), old);
        assert!(v.save_workspace(&old, &old).is_err());
        FAIL_SYNC.set(Some(0));
        assert!(v.save_workspace(&next, &old).is_err());
        assert_eq!(v.workspace().unwrap(), next);
        assert_eq!(a.path().read_dir().unwrap().count(), 0);
    }
    #[test]
    fn unknown_preferences_retained() {
        let a = tempfile::tempdir().unwrap();
        let v = Vault::open(a.path()).unwrap();
        let dir = v.state_dir("workspace", &v.root).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let raw = r#"{"future":true}"#;
        fs::write(&path, raw).unwrap();
        assert!(v.workspace().is_err());
        assert!(
            v.save_workspace(&Workspace::default(), &Workspace::default())
                .is_err()
        );
        assert_eq!(fs::read_to_string(path).unwrap(), raw);
    }
}
