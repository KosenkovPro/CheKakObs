//! Offline inspection of the distribution containing this process.
//! The local checksum list and ad-hoc signatures cannot authenticate a publisher.
use super::{
    CURRENT, TARGET,
    contents::{Contents, Folder},
    notices,
};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, openat, statat};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{Read, Seek},
    os::unix::fs::PermissionsExt,
    path::Path,
};
use vault::UiLanguage;
const PROGRAMS: [&str; 3] = ["CheKakObs", "ckobs", "chekakobs-mcp"];
const RESOURCES: &str = include_str!("../../../../scripts/package-resources.txt");
type Check<T> = Result<T, &'static str>;

#[derive(Default)]
pub(crate) struct Installation {
    pub problems: Vec<&'static str>,
    pub missing: Vec<String>,
    checked: usize,
    images: usize,
    notices: notices::Notices,
    contents: Contents,
}
impl Installation {
    pub fn state(&self) -> Value {
        json!({"checkedScope":if cfg!(target_os="linux"){"linuxPackage"}else{"macOSBundle"},
        "target":TARGET,"version":CURRENT,"consistent":self.problems.is_empty()&&self.missing.is_empty(),
        "checkedFiles":self.checked,"contents":self.contents.state(),"nativeImages":self.images,"licenses":self.notices.state(),
        "problems":self.problems,"missing":self.missing,"publisherVerified":false})
    }
    pub fn summary(&self, l: UiLanguage) -> String {
        let mut result = format!(
            "{} {} · {} {}/3 · {} {}",
            l.text("Файлов", "Files"),
            self.checked,
            l.text("Программ", "Programs"),
            self.images,
            l.text("Пакетов в списке лицензий", "Packages in license inventory"),
            self.notices.packages
        );
        result.push_str(&format!(
            " · {} {}/{}",
            l.text("Файлы лицензий", "License files"),
            self.notices.verified,
            self.notices.total
        ));
        if self.contents.directories > 0 {
            result.push_str(&format!(
                " · {} {} · {} {} · {} {} · {} {}",
                l.text("Папок", "Directories"),
                self.contents.directories,
                l.text("Лишних файлов", "Extra files"),
                self.contents.extra_files,
                l.text(
                    "Из них программ и библиотек",
                    "Including programs and libraries"
                ),
                self.contents.extra_binaries,
                l.text("Лишних папок", "Extra directories"),
                self.contents.extra_dirs
            ));
        }
        if !self.notices.manual.is_empty() {
            result.push_str(&format!(
                " · {} {}",
                l.text("Проверить вручную", "Manual review"),
                self.notices.manual.len()
            ));
        }
        if let Some(issue) = &self.notices.first_issue {
            result.push_str(&format!(" · {issue}"));
        }
        if self.problems.is_empty() && self.missing.is_empty() {
            result.push_str(l.text(" · расхождений не найдено", " · no discrepancies detected"));
        } else {
            result.push_str(l.text(" · проверьте установку — ", " · check installation — "));
            result.push_str(&self.problems.join(", "));
            for item in self.missing.iter().take(4) {
                result.push_str(&format!(" {item}"));
            }
        }
        result
    }
}

fn package_root(path: &Path) -> Check<File> {
    use std::os::unix::fs::OpenOptionsExt;
    File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| "packageRoot")
}

fn open_member(root: &File, name: &str) -> Check<File> {
    use std::os::unix::fs::MetadataExt;
    let mut parent = root.try_clone().map_err(|_| "packageRoot")?;
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        if !notices::component(part) {
            return Err("manifestPath");
        }
        let directory = parts.peek().is_some();
        let flags = OFlags::RDONLY
            | OFlags::NOFOLLOW
            | OFlags::CLOEXEC
            | if directory {
                OFlags::DIRECTORY
            } else {
                OFlags::NONBLOCK | OFlags::NOCTTY
            };
        parent = openat(&parent, part, flags, Mode::empty())
            .map_err(|_| "packageFile")?
            .into();
    }
    let meta = parent.metadata().map_err(|_| "packageFile")?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err("link");
    }
    Ok(parent)
}

impl Folder<'_> {
    fn inspect(&self, parent: &File, report: &mut Contents, remaining: &mut usize) -> Check<()> {
        let entries = Dir::read_from(parent).map_err(|_| "directory")?;
        report.directories += 1;
        let mut found = 0;
        for entry in entries {
            let entry = entry.map_err(|_| "directory")?;
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            *remaining = remaining.checked_sub(1).ok_or("size")?;
            let key = name.to_str().unwrap_or("");
            let stat = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| "directory")?;
            let kind = FileType::from_raw_mode(stat.st_mode);
            if let Some(child) = self.children.get(key) {
                if kind != FileType::Directory {
                    return Err("directory");
                }
                let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
                let dir = openat(parent, name, flags, Mode::empty()).map_err(|_| "directory")?;
                child.inspect(&File::from(dir), report, remaining)?;
                found += 1;
            } else if self.files.contains(key) {
                if kind != FileType::RegularFile || stat.st_nlink != 1 {
                    return Err("link");
                }
                report.files += 1;
                found += 1;
            } else if kind == FileType::Directory {
                report.extra_dirs += 1;
            } else {
                report.extra_files += 1;
                let lower = key.to_ascii_lowercase();
                if (kind == FileType::RegularFile && stat.st_mode & 0o111 != 0)
                    || lower.ends_with(".dylib")
                    || lower.ends_with(".so")
                    || lower.contains(".so.")
                {
                    report.extra_binaries += 1;
                }
            }
        }
        if found != self.files.len() + self.children.len() {
            return Err("contents");
        }
        Ok(())
    }
}

fn inventory<'a>(
    root: &File,
    names: impl IntoIterator<Item = &'a str>,
    report: &mut Contents,
) -> Check<()> {
    let mut tree = Folder::default();
    let mut budget = 32768;
    for name in names {
        tree.insert(name, &mut budget)?;
    }
    tree.inspect(root, report, &mut 100_000)?;
    report.finish()
}

pub(crate) fn check_image(file: &mut File, gui: bool) -> Check<()> {
    file.rewind().map_err(|_| "seek")?;
    let mut h = [0; 64];
    file.read_exact(&mut h).map_err(|_| "imageHeader")?;
    #[cfg(target_os = "linux")]
    let valid = &h[..6] == b"\x7fELF\x02\x01"
        && h[18..20] == [62, 0]
        && matches!(u16::from_le_bytes([h[16], h[17]]), 2 | 3);
    #[cfg(target_os = "macos")]
    let valid = h[..4] == [0xcf, 0xfa, 0xed, 0xfe]
        && h[4..8]
            == if cfg!(target_arch = "aarch64") {
                [12, 0, 0, 1]
            } else {
                [7, 0, 0, 1]
            }
        && h[12..16] == [2, 0, 0, 0];
    if !valid || file.metadata().map_err(|_| "image")?.permissions().mode() & 0o111 == 0 {
        return Err("imageArchitectureOrMode");
    }
    if gui {
        super::check_desktop_role(file)?;
    }
    Ok(())
}

fn read_json(file: &mut File, limit: u64) -> Check<Value> {
    file.rewind().map_err(|_| "seek")?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "read")?;
    if bytes.len() as u64 > limit {
        return Err("size");
    }
    serde_json::from_slice(&bytes).map_err(|_| "json")
}

#[cfg(target_os = "linux")]
fn inspect_root(root: &Path, result: &mut Installation) -> Check<()> {
    use sha2::{Digest, Sha256};
    use std::collections::BTreeSet;
    let package = package_root(root)?;
    let open = |name: &str| open_member(&package, name);
    let mut text = String::new();
    open("SHA256SUMS")?
        .take((8 << 20) + 1)
        .read_to_string(&mut text)
        .map_err(|_| "manifest")?;
    if text.len() > 8 << 20 {
        return Err("manifestSize");
    }
    result.checked += 1; // SHA256SUMS itself
    let required: BTreeSet<_> = RESOURCES
        .lines()
        .chain([
            "LICENSE",
            "BUILD.txt",
            "Cargo.lock",
            "START.md",
            "linux-runtime.json",
            "linux-desktop.py",
            "share/icons/hicolor/scalable/apps/pro.kosenkov.chekakobs.svg",
            "share/mime/packages/pro.kosenkov.chekakobs.xml",
            "share/applications/pro.kosenkov.chekakobs.desktop",
            "licenses/dependencies.json",
            "bin/CheKakObs",
            "bin/ckobs",
            "bin/chekakobs-mcp",
        ])
        .collect();
    let mut runtime = None;
    let mut plan = None;
    let mut license_hashes = std::collections::BTreeMap::new();
    let mut license_budget = 256u64 << 20;
    let mut programs = std::collections::BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut remaining = 4u64 << 30;
    let mut buffer = vec![0u8; 128 << 10];
    for line in text.lines() {
        let (expected, name) = line.split_once("  ").ok_or("manifest")?;
        if expected.len() != 64
            || !expected.bytes().all(|b| b.is_ascii_hexdigit())
            || name.len() > 4096
            || seen.len() >= 65536
            || !seen.insert(name)
        {
            return Err("manifestEntry");
        }
        if !required.contains(name) && name != "CANDIDATE.json" && !name.starts_with("licenses/") {
            return Err("unexpectedEntry");
        }
        let mut file = open(name)?;
        if name.starts_with("licenses/") && name != "licenses/dependencies.json" {
            license_hashes.insert(name, expected);
            license_budget = license_budget
                .checked_sub(file.metadata().map_err(|_| "licenseFile")?.len())
                .ok_or("licenseSize")?;
        }
        let mut digest = Sha256::new();
        loop {
            let n = file.read(&mut buffer).map_err(|_| "read")?;
            if n == 0 {
                break;
            }
            remaining = remaining.checked_sub(n as u64).ok_or("packageSize")?;
            digest.update(&buffer[..n]);
        }
        if super::hex_digest(&digest.finalize()) != expected {
            return Err("checksum");
        }
        result.checked += 1;
        if let Some(bin) = name.strip_prefix("bin/").filter(|p| PROGRAMS.contains(p)) {
            programs.insert(bin, expected);
            check_image(&mut file, bin == "CheKakObs")?;
            result.images += 1;
        } else if name == "linux-runtime.json" {
            runtime = Some(read_json(&mut file, 1 << 20)?);
        } else if name == "licenses/dependencies.json" {
            plan = Some(notices::plan(
                &read_json(&mut file, 16 << 20)?,
                &mut result.notices,
            )?);
        } else if name == "CANDIDATE.json" {
            let record = read_json(&mut file, 16384)?;
            if record["target"] != TARGET || record["version"] != CURRENT {
                return Err("candidate");
            }
        }
    }
    if let Some(runtime) = runtime {
        for (bin, digest) in programs {
            if runtime[bin]["sha256"] != digest {
                return Err("runtimeDigest");
            }
        }
    }
    let plan = plan.ok_or("licenseInventory")?;
    for name in &plan.expected {
        result.notices.first_issue = Some(name.clone());
        let hash = license_hashes
            .remove(name.as_str())
            .ok_or("licenseFileMissing")?;
        if plan
            .digests
            .get(name)
            .is_some_and(|pin| !pin.eq_ignore_ascii_case(hash))
        {
            return Err("pinned");
        }
        result.notices.verified += 1;
    }
    result.notices.first_issue = None;
    if !license_hashes.is_empty() {
        return Err("unexpectedLicenseFile");
    }
    result.notices.complete = true;
    if !seen.contains("CANDIDATE.json") && root.join("CANDIDATE.json").symlink_metadata().is_ok() {
        return Err("candidateNotListed");
    }
    for required in required {
        if !seen.contains(required) {
            result.missing.push(required.to_owned());
        }
    }
    inventory(
        &package,
        seen.into_iter().chain(["SHA256SUMS"]),
        &mut result.contents,
    )
}

#[cfg(target_os = "macos")]
fn inspect_root(root: &Path, result: &mut Installation) -> Check<()> {
    use std::process::{Command, Stdio};
    let app = root.parent().ok_or("bundle")?;
    if root.file_name().and_then(|n| n.to_str()) != Some("Contents")
        || app.extension().is_none_or(|e| e != "app")
    {
        return Err("bundle");
    }
    let package = package_root(root)?;
    let mut members = vec![
        "Info.plist".to_owned(),
        "_CodeSignature/CodeResources".to_owned(),
        "Resources/Legal/licenses/dependencies.json".to_owned(),
    ];
    for program in PROGRAMS {
        let path = format!("MacOS/{program}");
        let mut file = open_member(&package, &path).map_err(|_| program)?;
        members.push(path);
        check_image(&mut file, program == "CheKakObs")?;
        result.images += 1;
        result.checked += 1;
    }
    for name in RESOURCES
        .lines()
        .filter_map(|s| {
            if s.starts_with("apps/clipper/") || s.starts_with("examples/extensions/") {
                Some(s.to_owned())
            } else if s.starts_with("docs/") && s.contains("LICENSE") {
                Some(format!("Legal/{s}"))
            } else {
                None
            }
        })
        .chain(["Legal/LICENSE".to_owned(), "CheKakObs.icns".to_owned()])
    {
        let path = format!("Resources/{name}");
        if open_member(&package, &path).is_ok() {
            result.checked += 1;
        } else {
            result.missing.push(name);
        }
        members.push(path);
    }
    let mut index = open_member(&package, "Resources/Legal/licenses/dependencies.json")
        .map_err(|_| "licenses")?;
    let plan = notices::plan(&read_json(&mut index, 16 << 20)?, &mut result.notices)?;
    let mut remaining = 256u64 << 20;
    for name in &plan.expected {
        result.notices.first_issue = Some(name.clone());
        let path = format!("Resources/Legal/{name}");
        let mut file = open_member(&package, &path).map_err(|_| "licenseFileMissing")?;
        members.push(path);
        let size = file.metadata().map_err(|_| "licenseFile")?.len();
        remaining = remaining.checked_sub(size).ok_or("licenseSize")?;
        if let Some(pin) = plan.digests.get(name) {
            use sha2::{Digest, Sha256};
            let mut digest = Sha256::new();
            let mut buffer = [0u8; 16384];
            let mut left = size;
            loop {
                let read = file.read(&mut buffer).map_err(|_| "licenseRead")?;
                if read == 0 {
                    break;
                }
                left = left.checked_sub(read as u64).ok_or("licenseSize")?;
                digest.update(&buffer[..read]);
            }
            if left != 0 || !pin.eq_ignore_ascii_case(&super::hex_digest(&digest.finalize())) {
                return Err("pinned");
            }
        }
        result.notices.verified += 1;
        result.checked += 1;
    }
    result.notices.first_issue = None;
    result.checked += 1;
    inventory(
        &package,
        members.iter().map(String::as_str),
        &mut result.contents,
    )?;
    for path in [
        root.join("MacOS/ckobs"),
        root.join("MacOS/chekakobs-mcp"),
        app.to_owned(),
    ] {
        let ok = Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|_| "codesign")?;
        if !ok.success() {
            return Err("signature");
        }
    }
    // Info.plist and _CodeSignature/CodeResources are covered by codesign.
    result.checked += 2;
    result.notices.complete = true;
    Ok(())
}

pub(crate) fn inspect() -> Installation {
    let mut result = Installation::default();
    let outcome = std::env::current_exe()
        .map_err(|_| "executable")
        .and_then(|exe| {
            // The native-ui integration target has no installed binary identity.
            let host = option_env!("CARGO_BIN_NAME").ok_or("name")?;
            if exe.file_name().is_none_or(|name| name != host) {
                return Err("name");
            }
            let bin = exe.parent().ok_or("executable")?;
            let expected = if cfg!(target_os = "linux") {
                "bin"
            } else {
                "MacOS"
            };
            if bin.file_name().is_none_or(|name| name != expected) {
                return Err("layout");
            }
            inspect_root(bin.parent().ok_or("root")?, &mut result)
        });
    if let Err(code) = outcome {
        result.problems.push(code);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn inventory_counts_only_expected_directories_and_rejects_links() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path();
        fs::create_dir(base.join("bin")).unwrap();
        fs::write(base.join("bin/app"), "example").unwrap();
        let root = package_root(base).unwrap();
        let mut report = Contents::default();
        inventory(&root, ["bin/app"], &mut report).unwrap();
        assert_eq!((report.files, report.directories), (1, 2));
        assert!(report.complete);
        fs::create_dir(base.join("unused")).unwrap();
        fs::write(base.join("unused/private.so"), "").unwrap();
        fs::write(base.join("bin/extra.so.1"), "").unwrap();
        symlink("unused", base.join("alias")).unwrap();
        let mut report = Contents::default();
        assert_eq!(inventory(&root, ["bin/app"], &mut report), Err("contents"));
        assert_eq!(
            (report.extra_dirs, report.extra_files, report.extra_binaries),
            (1, 2, 1)
        );
        assert!(!report.state().to_string().contains("private"));
        assert!(open_member(&root, "alias/private.so").is_err());
        assert!(open_member(&root, "bin/../bin/app").is_err());
        fs::hard_link(base.join("bin/app"), base.join("copy")).unwrap();
        assert!(open_member(&root, "bin/app").is_err());
        assert_eq!(
            inventory(&root, ["bin/app"], &mut Contents::default()),
            Err("link")
        );
    }
}
