//! Manual checks only. The client never downloads an executable or runs an installer.
use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path, time::Duration};
use vault::Result;

mod contents;
mod notices;

fn hex_digest(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(hex, "{byte:02x}").expect("writing to a String");
    }
    hex
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) mod installation;
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "updates/unix_installation.rs"]
pub(crate) mod installation;

// Keep the selected object stable during hashing on Windows and never
// follow a final-component reparse point.
pub(crate) fn open_verification_file(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ | FILE_FLAG_OPEN_REPARSE_POINT (separate fields).
        options.share_mode(1).custom_flags(0x0020_0000);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(std::io::Error::other("Reparse point"));
        }
    }
    if !meta.is_file() {
        return Err(std::io::Error::other("Not a regular file"));
    }
    Ok(file)
}

pub(crate) const GUI_ID: &str = concat!(
    "CheKakObs/desktop/",
    env!("CARGO_PKG_VERSION"),
    "/",
    env!("CK_BUILD_TARGET")
);

// Distinguish the desktop from a renamed CLI or server. This is a package
// consistency check, not publisher authentication. Read only the sections
// needed for identification, including when launching from a debug build.
pub(crate) fn check_desktop_role(file: &mut File) -> std::result::Result<(), &'static str> {
    use object::{Object, ObjectSection};
    let cache = object::read::ReadCache::new(file);
    let binary = object::File::parse(&cache).map_err(|_| "imageFormat")?;
    let section = binary.section_by_name(".ckgui").ok_or("desktopRole")?;
    if section.size() != GUI_ID.len() as u64
        || section.data().map_err(|_| "desktopRole")? != GUI_ID.as_bytes()
    {
        return Err("desktopVersionOrTarget");
    }
    Ok(())
}

pub const TARGET: &str = env!("CK_BUILD_TARGET");
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES: &str = "https://github.com/KosenkovPro/CheKakObs/releases";
const API: &str = "https://api.github.com/repos/KosenkovPro/CheKakObs/releases?per_page=100";
const INVALID: &str = "Не удалось разобрать список выпусков GitHub";

#[derive(Clone)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub digest: String,
    pub target: Option<String>,
    compatible: Option<bool>,
}
pub struct Release {
    pub tag: String,
    pub version: Version,
    pub preview: bool,
    pub assets: Vec<Asset>,
}
pub struct Report {
    pub latest: Option<Release>,
    // Only populated when the newest release lacks a package for this build.
    pub fallback: Option<Release>,
    pub limited: bool,
}
// Match whole package names, including the release version. A substring
// such as "win" is also present in "darwin" and cannot identify the OS.
fn package_target(name: &str, version: &Version, digest: &str) -> Option<String> {
    let arch_version = version.to_string().replace("-rc.", "rc");
    if name == format!("chekakobs-{arch_version}-1-x86_64.pkg.tar.zst") {
        return Some("x86_64-unknown-linux-gnu".into());
    }
    let stem = name.strip_prefix("CheKakObs-")?;
    let package = stem
        .strip_prefix('v')
        .unwrap_or(stem)
        .strip_prefix(&version.to_string())?
        .strip_prefix('-')?;
    let (platform, suffix) = [
        ".tar.gz",
        ".zip",
        ".exe",
        ".msi",
        ".deb",
        ".AppImage",
        ".dmg",
    ]
    .into_iter()
    .find_map(|s| package.strip_suffix(s).map(|p| (p, s)))?;
    let platform = if let Some(local) = platform.strip_prefix("local-") {
        let (target, hash) = local.rsplit_once('-')?;
        if hash.len() != 16 || !digest.get(..16)?.eq_ignore_ascii_case(hash) {
            return None;
        }
        target
    } else {
        platform
    };
    let target = match platform {
        "windows-x64" => "x86_64-pc-windows-msvc",
        "windows-arm64" => "aarch64-pc-windows-msvc",
        "linux-x64" => "x86_64-unknown-linux-gnu",
        "ubuntu-x64" if suffix == ".deb" => "x86_64-unknown-linux-gnu",
        "linux-arm64" => "aarch64-unknown-linux-gnu",
        "macos-x64" => "x86_64-apple-darwin",
        "macos-arm64" => "aarch64-apple-darwin",
        other => other,
    };
    let (arch, os) = target.split_once('-')?;
    if !matches!(arch, "x86_64" | "aarch64" | "i686") && target != TARGET {
        return None;
    }
    let valid = match os {
        "pc-windows-msvc" => matches!(suffix, ".zip" | ".exe" | ".msi"),
        "unknown-linux-gnu" => matches!(suffix, ".tar.gz" | ".deb" | ".AppImage"),
        "apple-darwin" => matches!(suffix, ".tar.gz" | ".dmg" | ".zip"),
        _ => false,
    };
    valid.then(|| target.to_owned())
}

// Read the distribution once per check. The UI, CLI and MCP then make
// decisions from the same immutable snapshot, including during verification.
#[derive(Clone, Copy, Default)]
struct LinuxHost {
    is_ubuntu: bool,
    arch: Option<bool>,
    ubuntu: Option<bool>,
}

impl LinuxHost {
    fn current() -> Self {
        #[cfg(target_os = "linux")]
        {
            let info = std::fs::read_to_string("/etc/os-release")
                .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"));
            info.as_deref().map(Self::parse).unwrap_or_default()
        }
        #[cfg(not(target_os = "linux"))]
        Self::default()
    }

    #[cfg(any(target_os = "linux", test))]
    fn parse(info: &str) -> Self {
        let field = |key: &str| {
            let value = info
                .lines()
                .rev()
                .find_map(|line| line.trim().strip_prefix(key))?;
            value
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                .or(Some(value))
        };
        let Some(id) = field("ID=").filter(|id| !id.is_empty()) else {
            return Self::default();
        };
        let ubuntu = if id == "ubuntu" {
            field("VERSION_ID=").and_then(|v| {
                let (year, month) = v.split_once('.')?;
                let month = month.parse::<u32>().ok()?;
                if !(1..=12).contains(&month) {
                    return None;
                }
                Some((year.parse::<u32>().ok()?, month) >= (24, 4))
            })
        } else {
            Some(false)
        };
        Self {
            is_ubuntu: id == "ubuntu",
            arch: Some(id == "arch"),
            ubuntu,
        }
    }

    fn accepts(self, name: &str, target: Option<&str>, current: &str) -> Option<bool> {
        if target? != current {
            return Some(false);
        }
        if name.ends_with(".pkg.tar.zst") {
            return self.arch;
        }
        // The official portable archive is the input to the DEB build.
        // Switching containers cannot lower its Ubuntu runtime requirements.
        if name.ends_with("-ubuntu-x64.deb")
            || (self.is_ubuntu && name.ends_with("-linux-x64.tar.gz"))
        {
            return self.ubuntu;
        }
        if name.ends_with(".deb") && self.arch == Some(true) {
            return Some(false);
        }
        Some(true)
    }
}

impl Asset {
    pub fn compatible(&self) -> Option<bool> {
        self.compatible
    }

    fn parse(value: &Value, version: &Version, host: LinuxHost) -> Option<Self> {
        let name = value["name"].as_str()?;
        if value["state"] != "uploaded"
            || name.len() > 240
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
            || ![
                ".zip",
                ".tar.gz",
                ".dmg",
                ".msi",
                ".exe",
                ".deb",
                ".pkg.tar.zst",
                ".AppImage",
            ]
            .iter()
            .any(|s| name.ends_with(s))
        {
            return None;
        }
        let digest = value["digest"].as_str()?.strip_prefix("sha256:")?;
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let size = value["size"].as_u64()?;
        if size == 0 || size > 2 << 30 {
            return None;
        }
        let target = package_target(name, version, digest);
        Some(Self {
            name: name.into(),
            size,
            digest: digest.to_ascii_lowercase(),
            compatible: host.accepts(name, target.as_deref(), TARGET),
            target,
        })
    }
    pub fn verify(&self, path: &Path) -> Result<()> {
        let modified = "Файл изменился во время проверки";
        let info = path.symlink_metadata().map_err(|e| e.to_string())?;
        if !info.is_file() || info.len() != self.size {
            return Err("Размер файла не совпадает с выпуском".into());
        }
        let mut file = open_verification_file(path).map_err(|e| e.to_string())?;
        let opened = file.metadata().map_err(|_| modified)?;
        if opened.len() != self.size || opened.modified().ok() != info.modified().ok() {
            return Err(modified.into());
        }
        let mut hash = Sha256::new();
        let mut buf = vec![0; 128 * 1024];
        let mut left = self.size;
        while left > 0 {
            let n = left.min(buf.len() as u64) as usize;
            file.read_exact(&mut buf[..n]).map_err(|_| modified)?;
            hash.update(&buf[..n]);
            left -= n as u64;
        }
        let after = path.symlink_metadata().map_err(|_| modified)?;
        if !after.is_file()
            || file.read(&mut buf[..1]).map_err(|_| modified)? != 0
            || after.len() != info.len()
            || after.modified().ok() != info.modified().ok()
        {
            return Err(modified.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // A replacement may have the same size and preserved mtime.
            let identity = |m: &std::fs::Metadata| (m.dev(), m.ino(), m.ctime(), m.ctime_nsec());
            if identity(&info) != identity(&opened) || identity(&after) != identity(&opened) {
                return Err(modified.into());
            }
        }
        let actual = hex_digest(&hash.finalize());
        if actual != self.digest {
            return Err("SHA-256 не совпадает. Не устанавливайте этот файл.".into());
        }
        Ok(())
    }
}
impl Release {
    pub fn matching(&self) -> impl Iterator<Item = &Asset> {
        self.assets.iter().filter(|a| a.compatible() == Some(true))
    }
    pub fn recommended(&self) -> Option<&Asset> {
        let mut native = self.matching().filter(|asset| {
            asset.name.ends_with("-ubuntu-x64.deb") || asset.name.ends_with(".pkg.tar.zst")
        });
        if let Some(first) = native.next() {
            return native.next().is_none().then_some(first);
        }
        let mut matches = self.matching();
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    pub fn recommended_url(&self) -> Option<String> {
        // Both components are validated during parsing. Do not follow a
        // download host supplied in a release record.
        let asset = self.recommended()?;
        Some(format!(
            "{RELEASES}/download/{}/{}",
            self.tag.replace('+', "%2B"),
            asset.name.replace('+', "%2B")
        ))
    }

    pub fn url(&self) -> String {
        format!("{RELEASES}/tag/{}", self.tag)
    }
    pub fn newer(&self) -> bool {
        self.version
            .cmp_precedence(&Version::parse(CURRENT).expect("Cargo version"))
            .is_gt()
    }
}
impl Report {
    pub fn platform_update(&self) -> Option<&Release> {
        self.fallback.as_ref().or_else(|| {
            self.latest
                .as_ref()
                .filter(|r| r.newer() && r.matching().next().is_some())
        })
    }

    pub fn asset_for(&self, path: &Path) -> Result<(&Release, &Asset)> {
        let mut matches = self
            .latest
            .iter()
            .chain(&self.fallback)
            .flat_map(|release| release.assets.iter().map(move |asset| (release, asset)))
            .filter(|(_, asset)| path.file_name() == Some(std::ffi::OsStr::new(&asset.name)));
        match (matches.next(), matches.next()) {
            (Some(pair), None) => Ok(pair),
            (None, _) => Err(
                "Нет контрольной суммы для этого имени файла. Проверьте выпуск и исходное имя."
                    .into(),
            ),
            _ => Err("Найдено несколько файлов с одним именем. Сверка отменена.".into()),
        }
    }

    fn parse(data: &[u8], preview: bool) -> Result<Self> {
        let value: Value = serde_json::from_slice(data).map_err(|_| INVALID)?;
        let rows = value.as_array().ok_or(INVALID)?;
        let host = LinuxHost::current();
        let mut releases = Vec::new();
        for row in rows {
            if row["draft"].as_bool().ok_or(INVALID)? {
                continue;
            }
            let tag = row["tag_name"].as_str().ok_or(INVALID)?;
            if tag.len() > 128 {
                continue;
            }
            let Ok(version) = Version::parse(tag.strip_prefix('v').unwrap_or(tag)) else {
                continue;
            };
            let prerelease = row["prerelease"].as_bool().ok_or(INVALID)? || !version.pre.is_empty();
            if prerelease && !preview {
                continue;
            }
            let mut assets = row["assets"]
                .as_array()
                .ok_or(INVALID)?
                .iter()
                .filter_map(|asset| Asset::parse(asset, &version, host))
                .collect::<Vec<_>>();
            assets.sort_by_key(|a| match a.compatible() {
                Some(true) => 0,
                None => 1,
                Some(false) => 2,
            });
            releases.push(Release {
                tag: tag.into(),
                version,
                preview: prerelease,
                assets,
            });
        }
        // GitHub order is not SemVer order. Prefer stable releases on a tie.
        releases.sort_by(|a, b| {
            b.version
                .cmp_precedence(&a.version)
                .then_with(|| a.preview.cmp(&b.preview))
                .then_with(|| {
                    b.matching()
                        .next()
                        .is_some()
                        .cmp(&a.matching().next().is_some())
                })
                .then_with(|| a.tag.cmp(&b.tag))
        });
        let mut releases = releases.into_iter();
        let latest = releases.next();
        let fallback = if latest
            .as_ref()
            .is_some_and(|r| r.newer() && r.matching().next().is_none())
        {
            releases
                .find(|r| r.newer() && r.matching().next().is_some())
                .map(|mut release| {
                    release.assets.retain(|a| a.compatible() == Some(true));
                    release
                })
        } else {
            None
        };
        Ok(Self {
            latest,
            fallback,
            limited: rows.len() >= 100,
        })
    }
    pub fn status_in(&self, lang: vault::UiLanguage) -> String {
        if lang == vault::UiLanguage::Ru {
            return self.status();
        }
        let mut msg = match &self.latest {
            None => "No matching releases found".to_owned(),
            Some(r) => {
                let channel = if r.preview { "pre-release" } else { "stable" };
                let state = if r.newer() {
                    "Update available"
                } else {
                    "No updates"
                };
                format!(
                    "{state} · {} · {channel} · {TARGET} · {} matching files with SHA-256",
                    r.tag,
                    r.matching().count()
                )
            }
        };
        if let Some(r) = &self.fallback {
            msg.push_str(&format!(" · Update for this platform · {}", r.tag));
        }
        if self.limited {
            msg.push_str(" · First 100 releases checked");
        }
        msg
    }
    pub fn status(&self) -> String {
        let mut msg = match &self.latest {
            None => "Подходящие выпуски не найдены".to_owned(),
            Some(r) => {
                let channel = if r.preview {
                    "предварительный"
                } else {
                    "стабильный"
                };
                if r.newer() {
                    format!("Вышла новая версия · {} · {channel}", r.tag)
                } else {
                    format!("Новых версий нет. Найден выпуск {} · {channel}", r.tag)
                }
            }
        };
        if let Some(r) = &self.latest {
            let count = r.matching().count();
            if count == 0 {
                msg.push_str(&format!(". Для {TARGET} пакет с SHA-256 не распознан"));
            } else {
                msg.push_str(&format!(
                    ". Для {TARGET} найдено файлов с SHA-256 — {count}"
                ));
            }
        }
        if let Some(r) = &self.fallback {
            let channel = if r.preview {
                "предварительный"
            } else {
                "стабильный"
            };
            msg.push_str(&format!(
                ". Для этой платформы есть обновление {} · {channel}",
                r.tag
            ));
        }
        if self.limited {
            msg.push_str(". Просмотрены первые 100 выпусков")
        }
        msg
    }
    pub fn url(&self) -> String {
        self.latest
            .as_ref()
            .map(Release::url)
            .unwrap_or_else(|| RELEASES.into())
    }
}

pub(crate) fn http_agent(https_only: bool) -> ureq::Agent {
    use ureq::tls::{TlsConfig, TlsProvider};
    let tls = TlsConfig::builder().provider(TlsProvider::Rustls).build();
    ureq::Agent::config_builder()
        .https_only(https_only)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(15)))
        .tls_config(tls)
        .build()
        .new_agent()
}

pub(crate) fn localized_error(message: String, lang: vault::UiLanguage) -> String {
    if lang == vault::UiLanguage::Ru {
        return message;
    }
    match message.as_str() {
        INVALID => "Could not read the GitHub release list",
        "Файл изменился во время проверки" => {
            "The file changed during verification"
        }
        "Размер файла не совпадает с выпуском" => {
            "File size differs from the release"
        }
        "SHA-256 не совпадает. Не устанавливайте этот файл." => {
            "SHA-256 mismatch. Do not install this file."
        }
        "Нет контрольной суммы для этого имени файла. Проверьте выпуск и исходное имя." => {
            "No checksum for this file name. Check the release and the original file name."
        }
        "Найдено несколько файлов с одним именем. Сверка отменена." => {
            "Multiple files have this name. Verification cancelled."
        }
        "GitHub ограничил запросы. Повторите позже." => {
            "GitHub rate limit reached. Try again later."
        }
        "GitHub недоступен. Проверьте соединение и настройки HTTPS." => {
            "GitHub unavailable. Check your connection and HTTPS settings."
        }
        "Неожиданный ответ GitHub" => "Unexpected GitHub response",
        "Не удалось получить ответ GitHub в пределах 4 МиБ" => {
            "Could not read the GitHub response within the 4 MiB limit"
        }
        _ => return message.replace("GitHub вернул HTTP ", "GitHub returned HTTP "),
    }
    .into()
}

pub fn check(preview: bool) -> Result<Report> {
    let agent = http_agent(true);
    let mut response = agent
        .get(API)
        .header("User-Agent", "CheKakObs-Update-Check")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(403 | 429) => {
                "GitHub ограничил запросы. Повторите позже.".to_owned()
            }
            ureq::Error::StatusCode(code) => format!("GitHub вернул HTTP {code}"),
            _ => "GitHub недоступен. Проверьте соединение и настройки HTTPS.".to_owned(),
        })?;
    if response.status().as_u16() != 200 {
        return Err("Неожиданный ответ GitHub".into());
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(4 << 20)
        .read_to_vec()
        .map_err(|_| "Не удалось получить ответ GitHub в пределах 4 МиБ")?;
    Report::parse(&body, preview)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn package_names_require_version_architecture_and_container() {
        let version = Version::parse("0.1.0-alpha.1").unwrap();
        let digest = "a".repeat(64);
        let target = |name| package_target(name, &version, &digest);
        assert_eq!(
            target("CheKakObs-v0.1.0-alpha.1-windows-x64.zip").as_deref(),
            Some("x86_64-pc-windows-msvc")
        );
        assert_eq!(
            target("CheKakObs-0.1.0-alpha.1-local-aarch64-apple-darwin-aaaaaaaaaaaaaaaa.tar.gz")
                .as_deref(),
            Some("aarch64-apple-darwin")
        );
        for name in [
            "CheKakObs-v0.1.0-alpha.10-windows-x64.zip",
            "CheKakObs-v0.1.0-alpha.1-windows-x64.dmg",
            "CheKakObs-v0.1.0-alpha.1-linux-arm64-windows-x64.zip",
            "CheKakObs-0.1.0-alpha.1-local-x86_64-unknown-linux-gnu-bbbbbbbbbbbbbbbb.tar.gz",
        ] {
            assert!(target(name).is_none());
        }
    }

    #[test]
    fn platform_update_respects_channel_and_current_version() {
        if !(TARGET.ends_with("pc-windows-msvc")
            || TARGET.ends_with("apple-darwin")
            || TARGET.ends_with("unknown-linux-gnu"))
        {
            return;
        }
        let suffix = if cfg!(windows) { "zip" } else { "tar.gz" };
        let row = |version: &str, packaged: bool| {
            let assets = if packaged {
                vec![
                    json!({"name":format!("CheKakObs-{version}-{TARGET}.{suffix}"),
                    "state":"uploaded","size":1,"digest":format!("sha256:{}","0".repeat(64))}),
                ]
            } else {
                vec![]
            };
            json!({"tag_name":version,"draft":false,"prerelease":false,"assets":assets})
        };
        let data = json!([
            row("900.0.0", true),
            row("902.0.0", false),
            row("901.0.0-rc.2", true),
            row("899.0.0", true)
        ]);
        for (preview, expected) in [(false, "900.0.0"), (true, "901.0.0-rc.2")] {
            let report = Report::parse(data.to_string().as_bytes(), preview).unwrap();
            assert_eq!(report.latest.as_ref().unwrap().tag, "902.0.0");
            let platform = report.platform_update().unwrap();
            assert_eq!(platform.tag, expected);
            let name = &platform.recommended().unwrap().name;
            assert_eq!(report.asset_for(Path::new(name)).unwrap().0.tag, expected);
            assert_eq!(
                platform.recommended_url().unwrap(),
                format!("{RELEASES}/download/{expected}/{name}")
            );
        }
        let data = json!([
            row("902.0.0", false),
            row(CURRENT, true),
            row("0.0.0", true)
        ]);
        assert!(
            Report::parse(data.to_string().as_bytes(), true)
                .unwrap()
                .platform_update()
                .is_none()
        );
    }

    #[test]
    fn recommendations_select_the_native_package_on_each_supported_host() {
        let version = Version::parse("1.0.1").unwrap();
        let names = [
            "CheKakObs-v1.0.1-windows-x64.zip",
            "CheKakObs-v1.0.1-linux-x64.tar.gz",
            "CheKakObs-v1.0.1-ubuntu-x64.deb",
            "chekakobs-1.0.1-1-x86_64.pkg.tar.zst",
            "CheKakObs-v1.0.1-macos-x64.tar.gz",
            "CheKakObs-v1.0.1-macos-arm64.tar.gz",
        ];
        for (target, info, index) in [
            ("x86_64-pc-windows-msvc", "", 0),
            (
                "x86_64-unknown-linux-gnu",
                "ID='ubuntu'\nVERSION_ID=\"24.04\"",
                2,
            ),
            ("x86_64-unknown-linux-gnu", "ID=arch\n", 3),
            ("x86_64-unknown-linux-gnu", "ID=other", 1),
            ("x86_64-apple-darwin", "", 4),
            ("aarch64-apple-darwin", "", 5),
        ] {
            let host = LinuxHost::parse(info);
            let assets = names
                .iter()
                .map(|name| {
                    let digest = "a".repeat(64);
                    let platform = package_target(name, &version, &digest);
                    Asset {
                        name: name.to_string(),
                        digest,
                        size: 1,
                        compatible: host.accepts(name, platform.as_deref(), target),
                        target: platform,
                    }
                })
                .collect();
            let mut release = Release {
                tag: "v1.0.1".into(),
                version: version.clone(),
                preview: false,
                assets,
            };
            assert_eq!(release.recommended().unwrap().name, names[index]);
            assert_eq!(
                release.recommended_url().unwrap(),
                format!("{RELEASES}/download/v1.0.1/{}", names[index])
            );
            release.assets.push(release.assets[index].clone());
            assert!(release.recommended_url().is_none());
        }
        assert_eq!(
            LinuxHost::parse("ID=ubuntu\nVERSION_ID=22.04").ubuntu,
            Some(false)
        );
        assert_eq!(LinuxHost::parse("ID=ubuntu\nVERSION_ID=24.99").ubuntu, None);
        assert_eq!(LinuxHost::parse("ID=ubuntu").ubuntu, None);
        let target = "x86_64-unknown-linux-gnu";
        for (info, expected) in [
            ("ID=ubuntu\nVERSION_ID=22.04", Some(false)),
            ("ID=ubuntu", None),
            ("ID=ubuntu\nVERSION_ID=24.04", Some(true)),
            ("ID=arch", Some(true)),
        ] {
            let host = LinuxHost::parse(info);
            assert_eq!(host.accepts(names[1], Some(target), target), expected);
        }
    }

    #[test]
    fn no_recommendation_for_multiple_matching_packages() {
        let suffix = if cfg!(windows) { "zip" } else { "tar.gz" };
        let package = |prefix: &str| {
            json!({"name":format!("CheKakObs-{prefix}1.0.0-{TARGET}.{suffix}"),
            "state":"uploaded","size":1,"digest":format!("sha256:{}","0".repeat(64))})
        };
        let data = json!([{"tag_name":"v1.0.0","draft":false,"prerelease":false,
            "assets":[package("v"),package("")]}]);
        let release = Report::parse(data.to_string().as_bytes(), false)
            .unwrap()
            .latest
            .unwrap();
        assert!(release.recommended().is_none());
        if TARGET.ends_with("pc-windows-msvc")
            || TARGET.ends_with("apple-darwin")
            || TARGET.ends_with("unknown-linux-gnu")
        {
            assert_eq!(release.matching().count(), 2);
        }
    }
}
