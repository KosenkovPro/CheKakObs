//! Manual checks only. The client never downloads an executable or runs an installer.
use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path, time::Duration};
use vault::Result;

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) mod installation;

// Keep the selected object stable during hashing on Windows and never
// follow a final-component reparse point.
pub(crate) fn open_verification_file(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.read(true);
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
    if name == format!("chekakobs-{version}-1-x86_64.pkg.tar.zst") {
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

impl Asset {
    pub fn compatible(&self) -> Option<bool> {
        #[cfg(target_os = "linux")]
        if self.target.as_deref() == Some(TARGET) {
            let distro = if self.name.ends_with(".pkg.tar.zst") {
                Some("arch")
            } else if self.name.ends_with("-ubuntu-x64.deb") {
                Some("ubuntu")
            } else {
                None
            };
            if let Some(expected) = distro {
                let info = std::fs::read_to_string("/etc/os-release").ok()?;
                let id = info.lines().find_map(|line| line.strip_prefix("ID="))?;
                if id.trim_matches('"') != expected {
                    return Some(false);
                }
                if expected == "ubuntu" {
                    let version = info
                        .lines()
                        .find_map(|line| line.strip_prefix("VERSION_ID="))?;
                    let (year, month) = version.trim_matches('"').split_once('.')?;
                    return Some(
                        (year.parse::<u32>().ok()?, month.parse::<u32>().ok()?) >= (24, 4),
                    );
                }
            }
        }
        self.target.as_deref().map(|target| target == TARGET)
    }

    fn parse(value: &Value, version: &Version) -> Option<Self> {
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
        Some(Self {
            name: name.into(),
            size,
            digest: digest.to_ascii_lowercase(),
            target: package_target(name, version, digest),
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
        let digest = hash.finalize();
        let actual = digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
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
        #[cfg(target_os = "linux")]
        if let Some(native) = self.matching().find(|asset| {
            asset.name.ends_with("-ubuntu-x64.deb") || asset.name.ends_with(".pkg.tar.zst")
        }) {
            return Some(native);
        }
        let mut matches = self.matching();
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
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
                .filter_map(|asset| Asset::parse(asset, &version))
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
