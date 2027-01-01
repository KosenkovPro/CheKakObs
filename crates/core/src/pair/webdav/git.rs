//! Optional Git HTTPS transport. Keep the remote tree out of the vault.
//! No checkout, filters, submodules, hooks or repository-supplied commands.
use super::*;
use base64::Engine;
use std::cell::RefCell;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CHANGED: &str = "Ветка Git изменилась. Повторите сравнение";
const BAD_TREE: &str = "Неподдерживаемое дерево Git. Проверьте имена и типы файлов";
const MAX_TREE: usize = 32 * 1024 * 1024;
const FAILED: &str = "Ошибка Git. Проверьте HTTPS, доступ и существование ветки";

struct Entry {
    mode: String,
    oid: String,
    size: u64,
    selected: bool,
}

pub struct Git {
    exe: PathBuf,
    dir: tempfile::TempDir,
    endpoint: Endpoint,
    url: String,
    branch: String,
    auth: Option<String>,
    head: RefCell<String>,
    files: RefCell<BTreeMap<String, Entry>>,
    staged: RefCell<BTreeMap<String, Option<String>>>,
    names: RefCell<BTreeMap<String, String>>,
    cache: RefCell<BTreeMap<String, Vec<u8>>>,
}

fn oid(value: &str) -> Result<String> {
    if value.len() != 40 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(BAD_TREE.into());
    }
    Ok(value.to_owned())
}

// No PATH lookup or system launcher that could prompt to install developer tools.
#[cfg(windows)]
const EXECUTABLES: &[&str] = &[r"C:\Program Files\Git\mingw64\bin\git.exe"];
#[cfg(target_os = "macos")]
const EXECUTABLES: &[&str] = &[
    "/Library/Developer/CommandLineTools/usr/bin/git",
    "/Applications/Xcode.app/Contents/Developer/usr/bin/git",
];
#[cfg(not(any(windows, target_os = "macos")))]
const EXECUTABLES: &[&str] = &["/usr/bin/git"];

impl Git {
    fn executable() -> Option<PathBuf> {
        EXECUTABLES.iter().map(PathBuf::from).find(|p| p.is_file())
    }
    pub fn installed() -> bool {
        Self::executable().is_some()
    }
    pub fn connect(endpoint: &Endpoint, branch: &str, login: &str, password: &str) -> Result<Self> {
        if branch.is_empty()
            || branch.len() > 200
            || branch.starts_with('-')
            || branch.contains("..")
            || branch.split('/').any(|p| {
                p.is_empty() || p.starts_with('.') || p.ends_with('.') || p.ends_with(".lock")
            })
            || !branch
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))
        {
            return Err("Укажите имя существующей ветки Git".into());
        }
        let exe = Self::executable()
            .ok_or_else(|| format!("Установите Git · {}", EXECUTABLES.join(" / ")))?;
        let auth = if login.is_empty() && password.is_empty() {
            None
        } else {
            if login.is_empty()
                || login.contains(':')
                || login.chars().chain(password.chars()).any(char::is_control)
            {
                return Err("Проверьте имя и токен Git".into());
            }
            Some(format!(
                "Authorization: Basic {}",
                base64::engine::general_purpose::STANDARD.encode(format!("{login}:{password}"))
            ))
        };
        let url = endpoint.root.as_str().trim_end_matches('/').to_owned();
        if endpoint.root.path() == "/" {
            return Err("Нужен HTTPS-адрес репозитория".into());
        }
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = builder.prefix("ckobs-git-").tempdir().map_err(crate::err)?;
        std::fs::create_dir(dir.path().join("no-hooks")).map_err(crate::err)?;
        let git = Self {
            exe,
            dir,
            endpoint: endpoint.clone(),
            url,
            branch: format!("refs/heads/{branch}"),
            auth,
            head: Default::default(),
            files: Default::default(),
            staged: Default::default(),
            names: Default::default(),
            cache: Default::default(),
        };
        git.run(
            &["init", "--bare", "--template=", "--object-format=sha1", "."],
            &[],
            4096,
        )?;
        git.run(
            &[
                "fetch",
                "--no-tags",
                "--no-recurse-submodules",
                "--depth=1",
                "--no-auto-maintenance",
                "--",
                &git.url,
                &git.branch,
            ],
            &[],
            4096,
        )?;
        let head = git.id(&["rev-parse", "--verify", "FETCH_HEAD^{commit}"], &[])?;
        git.run(&["read-tree", &head], &[], 4096)?;
        git.head.replace(head);
        Ok(git)
    }

    fn run(&self, args: &[&str], input: &[u8], limit: usize) -> Result<Vec<u8>> {
        let network = matches!(args.first(), Some(&"fetch" | &"ls-remote" | &"push"));
        let mut cmd = Command::new(&self.exe);
        cmd.env_clear().current_dir(self.dir.path());
        #[cfg(windows)]
        {
            for key in ["SystemRoot", "WINDIR", "TEMP", "TMP", "SystemDrive"] {
                if let Some(value) = std::env::var_os(key) {
                    cmd.env(key, value);
                }
            }
            cmd.env(
            "PATH",
            r"C:\Program Files\Git\mingw64\bin;C:\Program Files\Git\usr\bin;C:\Windows\System32",
        );
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0)
                .env("PATH", "/usr/bin:/bin")
                .env("LC_ALL", "C")
                .env("TMPDIR", self.dir.path());
        }
        cmd.env("HOME", self.dir.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ALLOW_PROTOCOL", "https")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args([
                "-c",
                "credential.helper=",
                "-c",
                "http.followRedirects=false",
                "-c",
                "http.sslVerify=true",
                "-c",
                "core.hooksPath=no-hooks",
                "-c",
                "core.autocrlf=false",
                "-c",
                "core.protectNTFS=true",
                "-c",
                "fetch.fsckObjects=true",
                "-c",
                "user.name=CheKakObs",
                "-c",
                "user.email=sync@chekakobs.invalid",
            ])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if network && let Some(auth) = &self.auth {
            cmd.env("GIT_CONFIG_COUNT", "1")
                .env("GIT_CONFIG_KEY_0", "http.extraHeader")
                .env("GIT_CONFIG_VALUE_0", auth);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let mut child = cmd.spawn().map_err(|_| "Не удалось запустить Git")?;
        let mut stdin = child.stdin.take().ok_or(FAILED)?;
        let stdout = child.stdout.take().ok_or(FAILED)?;
        let input = input.to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let reader = std::thread::spawn(move || {
            let mut output = Vec::new();
            stdout
                .take(limit as u64 + 1)
                .read_to_end(&mut output)
                .map_err(|_| FAILED)?;
            if output.len() > limit {
                return Err("Превышен размер ответа Git");
            }
            Ok(output)
        });
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return Err(format!("Git · {} · {FAILED}", args[0])),
                Ok(None)
                    if start.elapsed() < Duration::from_secs(if network { 120 } else { 45 }) =>
                {
                    std::thread::sleep(Duration::from_millis(8))
                }
                _ => {
                    #[cfg(any(target_os = "linux", target_os = "macos"))]
                    {
                        use rustix::process::{Pid, Signal, kill_process_group};
                        let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Git не завершил операцию вовремя. Повторите сравнение".into());
                }
            }
        }
        writer.join().map_err(|_| FAILED)?.map_err(|_| FAILED)?;
        Ok(reader.join().map_err(|_| FAILED)??)
    }
    fn id(&self, args: &[&str], input: &[u8]) -> Result<String> {
        oid(std::str::from_utf8(&self.run(args, input, 128)?)
            .map_err(|_| BAD_TREE)?
            .trim())
    }
    pub fn verify(&self) -> Result<()> {
        let data = self.run(
            &[
                "ls-remote",
                "--exit-code",
                "--refs",
                "--",
                &self.url,
                &self.branch,
            ],
            &[],
            1024,
        )?;
        let expected = format!("{}\t{}", self.head.borrow(), self.branch);
        if std::str::from_utf8(&data).map_err(|_| CHANGED)?.trim_end() != expected {
            return Err(CHANGED.into());
        }
        Ok(())
    }
    pub fn scan(&self, selection: &Selection, attachments: bool) -> Result<Inventory> {
        let scope = Scope::from_selection(selection)?;
        let head = self.head.borrow().clone();
        let raw = self.run(
            &["ls-tree", "-r", "-t", "-l", "-z", "--full-tree", &head],
            &[],
            MAX_TREE,
        )?;
        let mut result = Inventory {
            git_commit: Some(head),
            ..Default::default()
        };
        let mut files = BTreeMap::new();
        let mut names = BTreeMap::new();
        if !raw.is_empty() && !raw.ends_with(&[0]) {
            return Err(BAD_TREE.into());
        }
        for (i, line) in raw.split(|b| *b == 0).filter(|v| !v.is_empty()).enumerate() {
            if i >= 100_000 {
                return Err("В Git больше 100000 объектов".into());
            }
            let (meta, path) = std::str::from_utf8(line)
                .map_err(|_| BAD_TREE)?
                .split_once('\t')
                .ok_or(BAD_TREE)?;
            if path.split('/').any(|c| c.starts_with('.')) {
                result.skipped += 1;
                continue;
            }
            self.endpoint.file_url(path)?;
            if names.insert(path_key(path), path.to_owned()).is_some() {
                return Err(BAD_TREE.into());
            }
            let parts = meta.split_whitespace().collect::<Vec<_>>();
            let [mode, kind, id, size] = parts.as_slice() else {
                return Err(BAD_TREE.into());
            };
            if *kind == "tree" && *mode == "040000" {
                result.collections.insert(path.to_owned());
                result.folders += 1;
                continue;
            }
            if *kind != "blob" || !matches!(*mode, "100644" | "100755") {
                return Err("Git содержит символические ссылки или подмодули".into());
            }
            let size = size.parse::<u64>().map_err(|_| BAD_TREE)?;
            let id = oid(id)?;
            let mut plain_size = Some(size);
            let logical = self.endpoint.logical_path(path, &mut plain_size)?;
            let selected = !scope.excludes(logical)
                && (logical.to_ascii_lowercase().ends_with(".md")
                    || attachments && attachment_path(logical));
            files.insert(
                path.to_owned(),
                Entry {
                    mode: mode.to_string(),
                    oid: id.clone(),
                    size,
                    selected,
                },
            );
            if !selected {
                result.skipped += 1;
                continue;
            }
            result.files.insert(
                logical.to_owned(),
                File {
                    etag: Some(id),
                    size: plain_size,
                    comparison: Comparison::Listed,
                    ..Default::default()
                },
            );
        }
        self.files.replace(files);
        self.names.replace(names);
        self.cache.borrow_mut().clear();
        Ok(result)
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep transport callbacks and the reviewed sync scope explicit at the operation boundary"
    )]
    pub fn compare(
        &self,
        local: &crate::Vault,
        account: &str,
        selection: &Selection,
        attachments: bool,
        previous: Option<&Inventory>,
        requested: &[Transfer],
        check: impl Fn() -> Result<()>,
    ) -> Result<Inventory> {
        self.verify()?;
        self.endpoint.compare_listing(
            local,
            account,
            selection,
            attachments,
            previous,
            requested,
            &check,
            || self.scan(selection, attachments),
            |url, tag, limit| {
                check()?;
                self.get(url, tag, limit)
            },
        )
    }
    fn path(&self, url: &str) -> Result<String> {
        let suffix = url
            .strip_prefix(self.endpoint.root.as_str())
            .ok_or(BAD_TREE)?;
        let path = suffix
            .split('/')
            .map(decode)
            .collect::<Result<Vec<_>>>()?
            .join("/");
        if self.endpoint.file_url(&path)?.as_str() != url {
            return Err(BAD_TREE.into());
        }
        Ok(path)
    }
    pub fn get(&self, url: &str, tag: &str, limit: usize) -> Result<Vec<u8>> {
        let path = self.path(url)?;
        let files = self.files.borrow();
        let file = files.get(&path).ok_or(CHANGED)?;
        if !file.selected || file.oid != tag || file.size > limit as u64 {
            return Err(CHANGED.into());
        }
        if let Some(bytes) = self.cache.borrow_mut().remove(&path) {
            return Ok(bytes);
        }
        // Avoid starting a Windows process for every small note. Only read
        // eligible objects in a bounded window, never filters or textconv.
        let mut requests = String::new();
        let mut wanted = Vec::new();
        let mut total = 0usize;
        for (name, item) in files.range(path.clone()..).take(512) {
            if !item.selected {
                continue;
            }
            if !wanted.is_empty() && item.size > (8 * 1024 * 1024usize).saturating_sub(total) as u64
            {
                break;
            }
            requests.push_str(&item.oid);
            requests.push('\n');
            total += item.size as usize;
            wanted.push((name, item));
        }
        let output = self.run(
            &["cat-file", "--batch"],
            requests.as_bytes(),
            total + 128 * wanted.len(),
        )?;
        let mut rest = output.as_slice();
        let mut cache = self.cache.borrow_mut();
        cache.clear();
        for (name, item) in wanted {
            let prefix = format!("{} blob {}\n", item.oid, item.size);
            rest = rest.strip_prefix(prefix.as_bytes()).ok_or(BAD_TREE)?;
            let (bytes, tail) = rest.split_at_checked(item.size as usize).ok_or(BAD_TREE)?;
            rest = tail.strip_prefix(b"\n").ok_or(BAD_TREE)?;
            if bytes.starts_with(b"version https://git-lfs.github.com/spec/v1") {
                return Err("Для синхронизации Git LFS нужен отдельный клиент".into());
            }
            cache.insert(name.clone(), bytes.to_vec());
        }
        if !rest.is_empty() {
            return Err(BAD_TREE.into());
        }
        cache.remove(&path).ok_or_else(|| CHANGED.into())
    }
    pub fn absent(&self, url: &str) -> Result<()> {
        let path = self.path(url)?;
        if self.staged.borrow().get(&path) == Some(&None) {
            return Ok(());
        }
        if self.files.borrow().contains_key(&path) || self.staged.borrow().contains_key(&path) {
            return Err(CHANGED.into());
        }
        Ok(())
    }
    pub fn stage(&self, url: &str, tag: Option<&str>, bytes: Option<&[u8]>) -> Result<()> {
        let path = self.path(url)?;
        let files = self.files.borrow();
        let existing = files.get(&path);
        if existing.map(|f| f.oid.as_str()) != tag || self.staged.borrow().contains_key(&path) {
            return Err(CHANGED.into());
        }
        if existing.is_some_and(|e| !e.selected) {
            return Err(BAD_TREE.into());
        }
        let mut names = self.names.borrow_mut();
        for end in path
            .match_indices('/')
            .map(|(i, _)| i)
            .chain(std::iter::once(path.len()))
        {
            let part = &path[..end];
            let key = path_key(part);
            if let Some(found) = names.get(&key) {
                if found != part || (end == path.len()) != files.contains_key(part) {
                    return Err(BAD_TREE.into());
                }
            } else {
                names.insert(key, part.to_owned());
            }
        }
        let record = if let Some(bytes) = bytes {
            if bytes.starts_with(b"version https://git-lfs.github.com/spec/v1") {
                return Err("Git LFS не поддерживается".into());
            }
            let blob = self.id(&["hash-object", "-w", "--stdin", "--no-filters"], bytes)?;
            let mode = existing.map_or("100644", |f| &f.mode);
            Some(format!("{mode} {blob}"))
        } else {
            None
        };
        self.staged.borrow_mut().insert(path, record);
        Ok(())
    }
    pub fn publish(&self) -> Result<()> {
        if self.staged.borrow().is_empty() {
            return Ok(());
        }
        self.verify()?;
        let mut index = Vec::new();
        for (path, record) in self.staged.borrow().iter() {
            let line = record
                .as_deref()
                .unwrap_or("0 0000000000000000000000000000000000000000");
            index.extend_from_slice(format!("{line}\t{path}\0").as_bytes());
        }
        self.run(&["update-index", "-z", "--index-info"], &index, 4096)?;
        let tree = self.id(&["write-tree"], &[])?;
        let parent = self.head.borrow().clone();
        // A directory/file collision or index normalization must not
        // silently delete an unrelated file in the remote repository.
        let diff = self.run(
            &[
                "diff-tree",
                "--no-commit-id",
                "-r",
                "--no-renames",
                "--name-only",
                "-z",
                &parent,
                &tree,
            ],
            &[],
            MAX_TREE,
        )?;
        let changed = std::str::from_utf8(&diff)
            .map_err(|_| BAD_TREE)?
            .split_terminator('\0')
            .collect::<BTreeSet<_>>();
        let staged = self.staged.borrow();
        if changed.len() != staged.len()
            || staged.keys().any(|name| !changed.contains(name.as_str()))
        {
            return Err("Набор изменений Git отличается от подтверждения".into());
        }
        drop(staged);
        let next = self.id(
            &["commit-tree", &tree, "-p", &parent, "-m", "CheKakObs sync"],
            &[],
        )?;
        // Require the precise reviewed tip. The commit always has that tip as its parent.
        let lease = format!("--force-with-lease={}:{}", self.branch, parent);
        self.run(
            &[
                "push",
                "--porcelain",
                "--no-recurse-submodules",
                &lease,
                "--",
                &self.url,
                &format!("{next}:{}", self.branch),
            ],
            &[],
            65536,
        )?;
        self.head.replace(next);
        self.staged.borrow_mut().clear();
        self.verify()
    }
}
