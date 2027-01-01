//! Offline check for the portable Windows x64 distribution. Inspect core files,
//! build metadata and the bounded license inventory without executing them.
mod associations;
mod inventory;
use super::{Digest, File, Path, Read, Sha256, Value, hex_digest, open_verification_file};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use vault::UiLanguage;

const FILES: &[&str] = &[
    "CheKakObs.exe",
    "ckobs.exe",
    "chekakobs-mcp.exe",
    "windows-runtime.json",
    "chekakobs-uri.ps1",
    "LICENSE",
    "BUILD.txt",
    "START.md",
    "Cargo.lock",
];
const HOST: &str = concat!(env!("CARGO_BIN_NAME"), ".exe");
const RUNTIME: &str = "windows-runtime.json";
type Check<T> = Result<T, &'static str>;

// Use the same default browser location as web/native.rs. A version from
// the loader may be a preview channel and is not a successful controller launch.
struct BrowserVersion {
    value: Option<String>,
    error: Option<String>,
    preview: bool,
}

fn browser_version() -> BrowserVersion {
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString, take_pwstr,
    };
    use windows::core::{PCWSTR, PWSTR};
    let mut raw = PWSTR::null();
    // SAFETY: null selects the default location. raw is writable for this
    // synchronous query. take_pwstr owns and frees the returned COM allocation.
    let result = unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut raw) };
    let text = take_pwstr(raw);
    let value = (result.is_ok()
        && !text.trim().is_empty()
        && text.len() <= 128
        && !text.chars().any(char::is_control))
    .then_some(text);
    let preview = value.as_deref().is_some_and(|s| {
        s.split_whitespace().any(|part| {
            ["beta", "dev", "canary"]
                .iter()
                .any(|p| part.eq_ignore_ascii_case(p))
        })
    });
    BrowserVersion {
        value,
        preview,
        error: result.err().map(|e| format!("0x{:08X}", e.code().0)),
    }
}

pub(crate) struct Installation {
    browser: BrowserVersion,
    associations: associations::Report,
    pub matched: usize,
    pub images: usize,
    resources: usize,
    pub problems: Vec<(&'static str, &'static str)>,
    pub libraries: Option<usize>,
    pub missing: BTreeSet<String>,
    pub contracts: usize,
    notices: inventory::Notices,
    contents: inventory::Contents,
    candidate: Option<Value>,
    local_build: Option<Value>,
}

impl Installation {
    pub fn state(&self) -> Value {
        json!({
            "checkedScope":"windowsCoreNoticesAndResources",
            "associations":self.associations.state(),
            "resources":{"files":inventory::RESOURCES.lines().count(),"matched":self.resources}, "required":FILES, "matched":self.matched,
            "licenses":self.notices.state(),"candidate":self.candidate,"localBuild":self.local_build,
            "contents":self.contents.state(),
            "target":super::TARGET,"version":super::CURRENT,"nativeImages":self.images,
            "checkedFiles":self.contents.files,
            "publisherVerified":false,
            "problems":self.problems.iter().map(|(_,code)|code).collect::<Vec<_>>(),
            "missing":self.missing,
            "consistent":self.problems.is_empty() && self.missing.is_empty(), "windowsX64Images":self.images,
            "issues":self.problems.iter().map(|(name,code)|json!({"file":name,"code":code})).collect::<Vec<_>>(),
            "webView2":{"version":self.browser.value,"previewChannel":self.browser.preview,"error":self.browser.error},
            "systemDllCount":self.libraries, "notFoundInSystem32":self.missing,
            "apiContractsSkipped":self.contracts
        })
    }

    pub fn summary(&self, lang: UiLanguage) -> String {
        let mut lines = vec![format!(
            "{} · {}/{}",
            lang.text("Совпали SHA-256", "Matching SHA-256 digests"),
            self.matched,
            FILES.len()
        )];
        lines.push(format!(
            "{} · {}/{}",
            lang.text(
                "Документация, Web Clipper и примеры",
                "Documentation, Web Clipper and examples"
            ),
            self.resources,
            inventory::RESOURCES.lines().count()
        ));
        if self.contents.directories > 0 {
            lines.push(format!(
                "{} · {} · {} · {}",
                lang.text("Файлы комплекта", "Package files"),
                self.contents.files,
                lang.text("Проверенные папки", "Folders inspected"),
                self.contents.directories
            ));
            if self.contents.extra_files + self.contents.extra_dirs > 0 {
                lines.push(format!(
                    "{} · {} · {} · {} · {} · {}",
                    lang.text("Лишние файлы", "Extra files"),
                    self.contents.extra_files,
                    lang.text("из них программы и библиотеки", "including binaries"),
                    self.contents.extra_binaries,
                    lang.text("Лишние папки", "Extra folders"),
                    self.contents.extra_dirs
                ));
            }
        }
        if self.images > 0 {
            lines.push(format!(
                "{} · {}/3",
                lang.text("Программы Windows x64", "Windows x64 programs"),
                self.images
            ));
        }
        if let Some(meta) = &self.candidate {
            let commit = meta["commit"].as_str().unwrap_or_default();
            lines.push(format!(
                "{} · {} · {:.12}",
                lang.text("Кандидат", "Candidate"),
                super::CURRENT,
                commit
            ));
        }
        if let Some(meta) = &self.local_build {
            lines.push(format!(
                "{} · {} · MCP {} · {:.12}",
                lang.text("Локальная сборка", "Local build"),
                super::CURRENT,
                chekakobs_mcp::SERVER_VERSION,
                meta["sourceSha256"].as_str().unwrap_or_default()
            ));
        }
        if self.notices.packages > 0 {
            lines.push(format!(
                "{} · {} · {} {}/{}",
                lang.text("Зависимости", "Dependencies"),
                self.notices.packages,
                lang.text("файлы лицензий", "notice files"),
                self.notices.verified,
                self.notices.total
            ));
        }
        if !self.notices.manual.is_empty() {
            lines.push(format!(
                "{} · {} · {}",
                lang.text(
                    "Нужна ручная проверка лицензий",
                    "Manual license review needed"
                ),
                self.notices.manual.len(),
                self.notices
                    .manual
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        lines.extend(self.associations.summary(lang));
        for &(name, code) in &self.problems {
            let why = match code {
                "missing" if name == "SHA256SUMS" => lang.text(
                    "манифест поставки не найден. Запустите приложение из распакованного комплекта.",
                    "package manifest missing. Run the app from the unpacked distribution.",
                ),
                "missing" => lang.text("файл отсутствует", "file missing"),
                "name" => lang.text("запущен файл с другим именем", "running executable has another name"),
                "unlisted" => lang.text("нет в SHA256SUMS", "not in SHA256SUMS"),
                "digest" => lang.text("SHA-256 не совпадает", "SHA-256 mismatch"),
                "invalid" => lang.text("некорректные данные", "invalid data"),
                "image" => lang.text("ожидается программа Windows x64", "expected a Windows x64 program"),
                "subsystem" => lang.text("неверная подсистема Windows", "wrong Windows subsystem"),
                "size" => lang.text("недопустимый размер", "invalid size"),
                "directory" if name == "System32" => lang.text("системная папка недоступна", "system directory unavailable"),
                "directory" => lang.text("папка комплекта недоступна или перенаправлена", "package folder unavailable or redirected"),
                "link" => lang.text("нельзя подтвердить единственную ссылку на файл","could not confirm a single file link"),
                "contents" => lang.text("состав папки отличается от комплекта", "folder contents differ from package"),
                "unexpectedManifest" => lang.text("в манифесте есть посторонняя запись", "unexpected manifest entry"),
                "inventory" => lang.text("перечень лицензий расходится с манифестом","notice list differs from manifest"),
                "candidate" => lang.text("не совпадает версия, платформа или ревизия","version, platform or revision mismatch"),
                "upstream" => lang.text("не совпадает источник или текст внешнего уведомления", "upstream notice or source differs"),
                "pinned" => lang.text("не совпадает обязательный текст лицензии","required license text differs"),
                _ => lang.text("чтение недоступно", "cannot read file"),
            };
            let file = if name == inventory::INDEX {
                self.notices.first_issue.as_deref().unwrap_or(name)
            } else {
                name
            };
            lines.push(format!("{file} · {why}"));
        }
        if let Some(total) = self.libraries {
            lines.push(format!(
                "{} · {}/{}",
                lang.text("DLL в System32", "DLLs in System32"),
                total - self.missing.len(),
                total
            ));
            if !self.missing.is_empty() {
                let names = self
                    .missing
                    .iter()
                    .take(6)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                lines.push(format!(
                    "{} · {names}{}",
                    lang.text("Не найдены", "Not found"),
                    if self.missing.len() > 6 { "…" } else { "" }
                ));
            }
        }
        let mut browser = format!(
            "WebView2 · {}",
            self.browser
                .value
                .as_deref()
                .unwrap_or_else(|| lang.text("версия не определена", "version unavailable"))
        );
        if self.browser.preview {
            browser.push_str(lang.text(" · предварительный канал Edge", " · Edge preview channel"));
        }
        if let Some(code) = &self.browser.error {
            browser.push_str(&format!(" · {code}"));
        }
        lines.push(browser);
        lines.join("\n")
    }
}

fn open(path: &Path, max: u64) -> Check<File> {
    let file = inventory::plain_file(path)?;
    let size = file.metadata().map_err(|_| "read")?.len();
    if size == 0 || size > max {
        return Err("size");
    }
    Ok(file)
}

fn system_directory() -> Option<PathBuf> {
    let mut buf = vec![0u16; 32768];
    // SAFETY: the buffer contains exactly the advertised number of writable UTF-16 units.
    let len = unsafe {
        windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
            buf.as_mut_ptr(),
            buf.len() as u32,
        )
    } as usize;
    (len > 0 && len < buf.len()).then(|| PathBuf::from(OsString::from_wide(&buf[..len])))
}

fn dependencies(data: &[u8], sums: &BTreeMap<&str, &str>) -> Check<BTreeSet<String>> {
    let value: Value = serde_json::from_slice(data).map_err(|_| "invalid")?;
    if value.as_object().map(|v| v.len()) != Some(3) {
        return Err("invalid");
    }
    let mut names = BTreeSet::new();
    for &file in &FILES[..3] {
        let program = &value[file.trim_end_matches(".exe")];
        let kind = if file == FILES[0] { "gui" } else { "console" };
        if program["subsystem"] != kind || program["sha256"] != *sums.get(file).ok_or("invalid")? {
            return Err("invalid");
        }
        let libs = program["dependencies"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 512)
            .ok_or("invalid")?;
        for entry in libs {
            let name = entry.as_str().ok_or("invalid")?;
            if !name.ends_with(".dll")
                || name.len() > 128
                || name.starts_with('.')
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.+-".contains(&b))
            {
                return Err("invalid");
            }
            names.insert(name.to_owned());
        }
    }
    Ok(names)
}

// Same PE constraints as scripts/release_set.py. Read through the very
// same handle as the digest, without executing the program or loading DLLs.
pub(crate) fn check_image(file: &mut File, gui: bool) -> Check<()> {
    use std::io::{Seek, SeekFrom};
    let mut dos = [0; 64];
    file.rewind().map_err(|_| "read")?;
    file.read_exact(&mut dos).map_err(|_| "image")?;
    let offset = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]);
    if &dos[..2] != b"MZ" || !(64..=65536).contains(&offset) {
        return Err("image");
    }
    file.seek(SeekFrom::Start(offset.into()))
        .map_err(|_| "read")?;
    let mut pe = [0; 94];
    file.read_exact(&mut pe).map_err(|_| "image")?;
    let word = |at: usize| u16::from_le_bytes([pe[at], pe[at + 1]]);
    if &pe[..4] != b"PE\0\0"
        || word(4) != 0x8664
        || word(20) < 70
        || word(22) & 0x2002 != 2
        || word(24) != 0x20b
    {
        return Err("image");
    }
    if word(92) != (if gui { 2 } else { 3 }) {
        return Err("subsystem");
    }
    if gui {
        super::check_desktop_role(file)?;
    }
    Ok(())
}

fn check_files(result: &mut Installation) -> Check<()> {
    let exe = std::env::current_exe().map_err(|_| "executable")?;
    let root = exe.parent().ok_or("executable")?;
    if !exe
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(HOST))
    {
        result.problems.push((HOST, "name"));
        return Ok(());
    }
    let _root = inventory::directory(root)?;
    let mut manifest = open(&root.join("SHA256SUMS"), 8 << 20)?;
    let mut text = String::new();
    manifest.read_to_string(&mut text).map_err(|_| "read")?;
    let mut sums = BTreeMap::new();
    for line in text.lines() {
        let (hash, name) = line.split_once("  ").ok_or("invalid")?;
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid");
        }
        if name.is_empty() || sums.len() >= 65536 || sums.insert(name, hash).is_some() {
            return Err("invalid");
        }
    }

    let mut folded = BTreeSet::new();
    if sums.keys().any(|name| !folded.insert(name.to_uppercase())) {
        return Err("invalid");
    }
    let mut runtime = Vec::new();
    let mut build = Vec::new();
    let mut handles = Vec::new();
    let mut buffer = vec![0; 128 * 1024];
    for &name in FILES {
        let mut verify = || -> Check<File> {
            let hash = sums.get(name).ok_or("unlisted")?;
            let max = if name == RUNTIME {
                256 << 10
            } else if name == "BUILD.txt" {
                16384
            } else if name.ends_with(".exe") {
                2u64 << 30
            } else {
                16 << 20
            };
            let mut file = open(&root.join(name), max)?;
            let mut digest = Sha256::new();
            loop {
                let n = file.read(&mut buffer).map_err(|_| "read")?;
                if n == 0 {
                    break;
                }
                digest.update(&buffer[..n]);
                if name == RUNTIME {
                    runtime.extend_from_slice(&buffer[..n]);
                } else if name == "BUILD.txt" {
                    build.extend_from_slice(&buffer[..n]);
                }
            }
            let actual = hex_digest(&digest.finalize());
            if !actual.eq_ignore_ascii_case(hash) {
                return Err("digest");
            }
            Ok(file)
        };
        match verify() {
            Ok(mut file) => {
                result.matched += 1;
                if name.ends_with(".exe") {
                    match check_image(&mut file, name == FILES[0]) {
                        Ok(()) => result.images += 1,
                        Err(code) => result.problems.push((name, code)),
                    }
                }
                // Keep the verified files locked against write/delete through the inventory check.
                handles.push(file);
            }
            Err(code) => result.problems.push((name, code)),
        }
    }
    result.resources = inventory::resources(root, &sums, &mut result.problems);
    if !result.problems.iter().any(|(name, _)| *name == "BUILD.txt") {
        match inventory::local_build(&build, sums.contains_key(inventory::CANDIDATE)) {
            Ok(meta) => result.local_build = meta,
            Err(code) => result.problems.push(("BUILD.txt", code)),
        }
    }
    match inventory::candidate(root, &sums) {
        Ok(meta) => result.candidate = meta,
        Err(code) => result.problems.push((inventory::CANDIDATE, code)),
    }
    if let Err(code) = inventory::notices(root, &sums, &mut result.notices) {
        result.problems.push((inventory::INDEX, code));
    } else if let Err(code) = inventory::contents(root, &sums, &mut result.contents) {
        result.problems.push(("SHA256SUMS", code));
    }
    if result
        .problems
        .iter()
        .any(|(name, _)| *name == RUNTIME || name.ends_with(".exe"))
    {
        return Ok(());
    }
    match (dependencies(&runtime, &sums), system_directory()) {
        (Ok(libs), Some(system)) => {
            let mut total = 0;
            for name in libs {
                if name.starts_with("api-ms-") || name.starts_with("ext-ms-") {
                    result.contracts += 1;
                    continue;
                }
                total += 1;
                if !system.join(&name).is_file() {
                    result.missing.insert(name);
                }
            }
            result.libraries = Some(total);
        }
        (Err(code), _) => result.problems.push((RUNTIME, code)),
        (_, None) => result.problems.push(("System32", "directory")),
    }
    Ok(())
}

pub(crate) fn inspect() -> Installation {
    let mut result = Installation {
        browser: browser_version(),
        associations: associations::inspect(),
        matched: 0,
        images: 0,
        resources: 0,
        problems: Vec::new(),
        libraries: None,
        missing: BTreeSet::new(),
        contracts: 0,
        notices: inventory::Notices::default(),
        contents: inventory::Contents::default(),
        candidate: None,
        local_build: None,
    };
    if let Err(code) = check_files(&mut result) {
        let file = if code == "executable" {
            HOST
        } else {
            "SHA256SUMS"
        };
        result.problems.push((file, code));
    }
    result
}
