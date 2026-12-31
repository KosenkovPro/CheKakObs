//! Bound the amount of work and keep each directory open while verifying its
//! children. Never treat a manifest entry as an absolute or unrestricted path.
use super::*;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

pub(super) const INDEX: &str = "licenses/dependencies.json";
pub(super) const CANDIDATE: &str = "CANDIDATE.json";
const PINS: &str = include_str!("../../../../../scripts/tls-notices.json");
type Sums<'a> = BTreeMap<&'a str, &'a str>;

#[derive(Default)]
pub(super) struct Notices {
    pub packages: usize,
    pub total: usize,
    pub verified: usize,
    pub manual: Vec<String>,
    pub first_issue: Option<String>,
    pub complete: bool,
}

impl Notices {
    pub fn state(&self) -> Value {
        json!({"packages":self.packages,"files":self.total,"matched":self.verified,
        "manualReviewCount":self.manual.len(),"manualReviewExamples":self.manual.iter().take(8).collect::<Vec<_>>(),
        "firstIssue":self.first_issue,"complete":self.complete})
    }
}

fn component(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 255
        && !name.ends_with(['.', ' '])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+ ()@".contains(&b))
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
}

pub(super) fn directory(path: &Path) -> Check<File> {
    let handle = File::options()
        .read(true)
        .share_mode(1)
        .custom_flags(0x0200_0000 | 0x0020_0000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
        .open(path)
        .map_err(|_| "directory")?;
    let meta = handle.metadata().map_err(|_| "read")?;
    if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
        return Err("directory");
    }
    Ok(handle)
}

pub(super) fn plain_file(path: &Path) -> Check<File> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let file = open_verification_file(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "missing"
        } else {
            "read"
        }
    })?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the live file handle and writable info buffer span this call.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.nNumberOfLinks != 1
    {
        return Err("link");
    }
    Ok(file)
}

fn verified_json(root: &Path, name: &str, sums: &Sums, max: u64) -> Check<Value> {
    let expected = sums.get(name).ok_or("unlisted")?;
    let file = plain_file(&root.join(name))?;
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "read")?;
    if bytes.len() as u64 > max {
        return Err("size");
    }
    if !hex_digest(&Sha256::digest(&bytes)).eq_ignore_ascii_case(expected) {
        return Err("digest");
    }
    serde_json::from_slice(&bytes).map_err(|_| "invalid")
}

pub(super) fn candidate(root: &Path, sums: &Sums) -> Check<Option<Value>> {
    if !sums.contains_key(CANDIDATE) {
        return match root.join(CANDIDATE).symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            _ => Err("unlisted"),
        };
    }
    let v = verified_json(root, CANDIDATE, sums, 16384)?;
    let commit = v["commit"].as_str().ok_or("invalid")?;
    if !matches!(commit.len(), 40 | 64)
        || !commit
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err("candidate");
    }
    let mut meta = program_versions(&v)?;
    meta["commit"] = json!(commit);
    Ok(Some(meta))
}

fn program_versions(v: &Value) -> Check<Value> {
    if v["target"] != super::super::TARGET
        || v["version"] != super::super::CURRENT
        || v["mcp_version"] != chekakobs_mcp::SERVER_VERSION
    {
        return Err("candidate");
    }
    if !v["windows_signer"].is_null()
        && !v["windows_signer"].as_str().is_some_and(|s| {
            s.len() == 40
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase())
        })
    {
        return Err("invalid");
    }
    Ok(json!({"target":v["target"],"version":v["version"],
        "mcpVersion":v["mcp_version"],"declaredSigner":v["windows_signer"]}))
}

/// BUILD.txt has already passed SHA256SUMS verification. The local source
/// fingerprint is a declaration, not a signature or a Git commit.
pub(super) fn local_build(bytes: &[u8], has_candidate: bool) -> Check<Option<Value>> {
    const PREFIX: &str = "CheKakObs-local-v1 ";
    let text = std::str::from_utf8(bytes).map_err(|_| "invalid")?;
    let mut entries = text
        .lines()
        .filter(|line| line.starts_with("CheKakObs-local-"));
    let Some(entry) = entries.next() else {
        return Ok(None); // Regular distribution or legacy package.
    };
    if has_candidate || entries.next().is_some() {
        return Err("candidate");
    }
    let record = entry.strip_prefix(PREFIX).ok_or("invalid")?;
    let v: Value = serde_json::from_str(record).map_err(|_| "invalid")?;
    let obj = v.as_object().ok_or("invalid")?;
    let source = v["source_sha256"].as_str().ok_or("invalid")?;
    if obj.len() != 5
        || !obj.contains_key("windows_signer")
        || source.len() != 64
        || !source
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    {
        return Err("invalid");
    }
    let mut meta = program_versions(&v)?;
    meta["sourceSha256"] = json!(source);
    Ok(Some(meta))
}

pub(super) fn notices(root: &Path, sums: &Sums, report: &mut Notices) -> Check<()> {
    let base = root.join("licenses");
    let _guard = directory(&base)?;
    let index = verified_json(root, INDEX, sums, 16 << 20)?;
    if index["target"] != super::super::TARGET {
        return Err("candidate");
    }
    let packages = index["packages"]
        .as_array()
        .filter(|p| !p.is_empty() && p.len() <= 8192)
        .ok_or("invalid")?;
    let upstream: Value =
        serde_json::from_str(include_str!("../../../../../docs/upstream/index.json"))
            .map_err(|_| "invalid")?;
    let mut pins = BTreeMap::new();
    for entry in upstream.as_array().ok_or("invalid")? {
        for folder in entry["packages"].as_array().ok_or("invalid")? {
            if pins
                .insert(folder.as_str().ok_or("invalid")?, entry)
                .is_some()
            {
                return Err("invalid");
            }
        }
    }
    let mut folders = BTreeSet::new();
    let mut expected = BTreeSet::new();
    let mut manual = BTreeSet::new();
    for p in packages {
        let name = p["name"].as_str().ok_or("invalid")?;
        let version = p["version"].as_str().ok_or("invalid")?;
        let folder = format!("{name}-{version}");
        if !component(&folder)
            || name.is_empty()
            || semver::Version::parse(version).is_err()
            || !folders.insert(folder.clone())
        {
            return Err("invalid");
        }
        let files = p["files"].as_array().ok_or("invalid")?;
        let mut supplements = files
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| s.starts_with("upstream/"));
        let first = supplements.next();
        if first.is_some() || !p["upstream"].is_null() {
            report.first_issue = Some(folder.clone());
            let pin = pins.get(folder.as_str()).ok_or("upstream")?;
            let relative = format!("upstream/{}", pin["file"].as_str().ok_or("invalid")?);
            let name = format!("licenses/{folder}/{relative}");
            if first != Some(relative.as_str())
                || supplements.next().is_some()
                || ["source", "revision", "license", "sha256"]
                    .iter()
                    .any(|&field| p["upstream"].get(field) != pin.get(field))
                || sums.get(name.as_str()).copied() != pin["sha256"].as_str()
            {
                return Err("upstream");
            }
            report.first_issue = None;
        }
        let has_text = files.iter().filter_map(Value::as_str).any(|s| {
            let lower = s.to_ascii_lowercase();
            ["license", "licence", "copying"]
                .iter()
                .any(|needle| lower.contains(needle))
        }) || p["upstream"]["license"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty());
        if !p["license"].as_str().is_some_and(|s| !s.trim().is_empty())
            || files.is_empty()
            || !has_text
        {
            manual.insert(folder.clone());
        }
        for f in files {
            let relative = f.as_str().ok_or("invalid")?;
            if relative.len() > 1024
                || relative.split('/').count() > 12
                || !relative.split('/').all(component)
                || expected.len() >= 32768
                || !expected.insert(format!("licenses/{folder}/{relative}"))
            {
                return Err("invalid");
            }
        }
    }
    let mut declared = BTreeSet::new();
    for value in index["manual_review"].as_array().ok_or("invalid")? {
        let folder = value
            .as_str()
            .filter(|s| folders.contains(*s))
            .ok_or("invalid")?;
        if !declared.insert(folder.to_owned()) {
            return Err("invalid");
        }
    }
    if !manual.is_subset(&declared) {
        return Err("inventory");
    }
    report.packages = folders.len();
    report.manual = declared.into_iter().collect();
    report.total = expected.len();
    let pins: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_str(PINS).map_err(|_| "invalid")?;
    for (folder, files) in pins {
        for (relative, hash) in files {
            let path = format!("licenses/{folder}/{relative}");
            if !expected.contains(&path)
                || !sums
                    .get(path.as_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(&hash))
            {
                report.first_issue = Some(path);
                return Err("pinned");
            }
        }
    }
    for &path in sums.keys().filter(|s| s.starts_with("licenses/")) {
        if path != INDEX && !expected.contains(path) {
            return Err("inventory");
        }
    }
    let mut remaining = 256u64 << 20;
    let mut buffer = vec![0; 64 * 1024];
    for path in expected {
        report.first_issue = Some(path.clone());
        let hash = sums.get(path.as_str()).ok_or("unlisted")?;
        let mut current = base.clone();
        let mut guards = Vec::new();
        let mut parts = path.split('/').skip(1).peekable();
        while let Some(part) = parts.next() {
            current.push(part);
            if parts.peek().is_some() {
                guards.push(directory(&current)?)
            }
        }
        verify_digest(&current, hash, &mut remaining, &mut buffer)?;
        report.verified += 1;
    }
    report.first_issue = None;
    report.complete = true;
    Ok(())
}

fn verify_digest(path: &Path, hash: &str, remaining: &mut u64, buffer: &mut [u8]) -> Check<()> {
    let mut file = plain_file(path)?;
    let len = file.metadata().map_err(|_| "read")?.len();
    if len > 16 << 20 || len > *remaining {
        return Err("size");
    }
    *remaining -= len;
    let mut digest = Sha256::new();
    let mut reader = (&mut file).take(len);
    loop {
        let n = reader.read(buffer).map_err(|_| "read")?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    if reader.limit() != 0 || !hex_digest(&digest.finalize()).eq_ignore_ascii_case(hash) {
        return Err("digest");
    }
    Ok(())
}

pub(super) const RESOURCES: &str = include_str!("../../../../../scripts/package-resources.txt");

pub(super) fn resources(
    root: &Path,
    sums: &Sums,
    issues: &mut Vec<(&'static str, &'static str)>,
) -> usize {
    let mut remaining = 128u64 << 20;
    let mut buffer = vec![0; 64 * 1024];
    let mut matched = 0;
    for name in RESOURCES.lines() {
        let mut check = || -> Check<()> {
            let hash = sums.get(name).ok_or("unlisted")?;
            let mut guards = Vec::new();
            let mut path = root.to_path_buf();
            let mut parts = name.split('/').peekable();
            while let Some(part) = parts.next() {
                if !component(part) {
                    return Err("invalid");
                }
                path.push(part);
                if parts.peek().is_some() {
                    guards.push(directory(&path)?);
                }
            }
            verify_digest(&path, hash, &mut remaining, &mut buffer)
        };
        match check() {
            Ok(()) => matched += 1,
            Err(code) => issues.push((name, code)),
        }
    }
    matched
}

#[derive(Default)]
pub(super) struct Contents {
    pub directories: usize,
    pub files: usize,
    pub extra_files: usize,
    pub extra_dirs: usize,
    pub extra_binaries: usize,
    pub complete: bool,
}

impl Contents {
    pub fn state(&self) -> Value {
        json!({"complete":self.complete,"directories":self.directories,"files":self.files,
            "extraFiles":self.extra_files,"extraDirectories":self.extra_dirs,
            "extraBinaries":self.extra_binaries})
    }
}

// Enumerate only the expected directories, pinned without following
// reparse points. Neither open nor disclose the names of unrelated files.
#[derive(Default)]
struct Folder<'a> {
    children: BTreeMap<&'a str, Folder<'a>>,
    files: BTreeSet<&'a str>,
}

impl<'a> Folder<'a> {
    fn insert(&mut self, path: &'a str, budget: &mut usize) -> Check<()> {
        let mut current = self;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if !component(part) || current.files.contains(part) {
                return Err("invalid");
            }
            if parts.peek().is_none() {
                if current.children.contains_key(part) {
                    return Err("invalid");
                }
                current.files.insert(part);
                return Ok(());
            }
            if !current.children.contains_key(part) {
                *budget = budget.checked_sub(1).ok_or("size")?;
            }
            current = current.children.entry(part).or_default();
        }
        Err("invalid")
    }

    fn inspect(&self, path: &Path, report: &mut Contents, remaining: &mut usize) -> Check<()> {
        let _dir = directory(path)?;
        report.directories += 1;
        let mut found = 0;
        for entry in std::fs::read_dir(path).map_err(|_| "directory")? {
            *remaining = remaining.checked_sub(1).ok_or("size")?;
            let entry = entry.map_err(|_| "directory")?;
            let name = entry.file_name();
            let key = name.to_str().unwrap_or("");
            let kind = entry.file_type().map_err(|_| "directory")?;
            if let Some(child) = self.children.get(key) {
                if !kind.is_dir() {
                    return Err("directory");
                }
                child.inspect(&entry.path(), report, remaining)?;
                found += 1;
            } else if self.files.contains(key) {
                if !kind.is_file()
                    || entry.metadata().map_err(|_| "read")?.file_attributes() & 0x400 != 0
                {
                    return Err("link");
                }
                report.files += 1;
                found += 1;
            } else if kind.is_dir() {
                report.extra_dirs += 1;
            } else {
                report.extra_files += 1;
                if binary(key) {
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

fn binary(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "exe" | "dll" | "sys" | "com" | "scr" | "cpl" | "ocx"
        )
    })
}

// Called only after notices() has validated every licenses/ path against
// the checksum-verified index, including its length and depth bounds.
pub(super) fn contents(root: &Path, sums: &Sums, report: &mut Contents) -> Check<()> {
    let mut tree = Folder::default();
    let mut budget = 32768;
    tree.insert("SHA256SUMS", &mut budget)?;
    for &path in sums.keys() {
        if !FILES.contains(&path)
            && (binary(path)
                || !(path == CANDIDATE
                    || path.starts_with("licenses/")
                    || RESOURCES.lines().any(|r| r == path)))
        {
            return Err("unexpectedManifest");
        }
        tree.insert(path, &mut budget)?;
    }
    tree.inspect(root, report, &mut 100_000)?;
    report.complete = true;
    if report.extra_files > 0 || report.extra_dirs > 0 {
        return Err("contents");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn extra_entries_are_counted_without_descending_into_other_folders() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("SHA256SUMS"), "").unwrap();
        fs::write(root.join("LICENSE"), "example").unwrap();
        fs::create_dir(root.join("docs")).unwrap();
        fs::write(root.join("docs/AUTOMATION.md"), "example").unwrap();
        let mut sums = Sums::from([("LICENSE", ""), ("docs/AUTOMATION.md", "")]);
        let mut report = Contents::default();
        contents(root, &sums, &mut report).unwrap();
        assert!(report.complete);
        assert_eq!((report.files, report.directories), (3, 2));

        fs::create_dir(root.join("other")).unwrap();
        fs::write(root.join("other/hidden.dll"), "").unwrap();
        fs::write(root.join("extra.DLL"), "").unwrap();
        fs::write(root.join("docs/other.txt"), "").unwrap();
        let mut report = Contents::default();
        assert_eq!(contents(root, &sums, &mut report), Err("contents"));
        assert!(report.complete);
        assert_eq!(
            (report.extra_dirs, report.extra_files, report.extra_binaries),
            (1, 2, 1)
        );
        assert!(!report.state().to_string().contains("hidden.dll"));

        sums.insert("extra.DLL", "");
        let mut report = Contents::default();
        assert_eq!(
            contents(root, &sums, &mut report),
            Err("unexpectedManifest")
        );
        assert!(!report.complete);
    }
}
