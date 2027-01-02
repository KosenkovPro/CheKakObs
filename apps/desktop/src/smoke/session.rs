//! Repeat the ordinary P1 route without restarting GPUI between vaults.
#[cfg(windows)]
use super::tree_bench;
use super::{App, Window, scripted_key};
use std::time::Instant;
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::Threading::{GetCurrentProcess, GetProcessHandleCount, GetProcessTimes},
};

pub(super) struct Session {
    pairs: usize,
    completed: usize,
    start: Option<Instant>,
    previous: Option<(Instant, u64)>,
}

pub(super) fn route_key(key: &'static str, w: &mut Window, cx: &mut App) {
    #[cfg(target_os = "macos")]
    let key = match key {
        "ctrl-o" => "cmd-o",
        "ctrl-enter" => "cmd-enter",
        "ctrl-p" => "cmd-p",
        "ctrl-e" => "cmd-e",
        "ctrl-shift-f" => "cmd-shift-f",
        "ctrl-z" => "cmd-z",
        "ctrl-y" => "cmd-shift-z",
        "ctrl-w" => "cmd-w",
        "ctrl-t" => "cmd-t",
        "ctrl-shift-t" => "cmd-shift-t",
        "ctrl-g" => "cmd-g",
        "ctrl-," => "cmd-,",
        other => other,
    };
    scripted_key(key, w, cx);
}

#[cfg(unix)]
fn resources() -> (u64, u64) {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage writes the entire structure on success.
    let usage = unsafe {
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()), 0);
        usage.assume_init()
    };
    let us = |t: libc::timeval| (t.tv_sec as u64) * 1_000_000 + t.tv_usec as u64;
    let unit = if cfg!(target_os = "macos") { 1 } else { 1024 };
    (
        us(usage.ru_utime) + us(usage.ru_stime),
        usage.ru_maxrss as u64 * unit,
    )
}

#[cfg(windows)]
fn resources() -> (u64, u32) {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let mut handles = 0;
    // SAFETY: this process's pseudo-handle is valid; all outputs point at
    // disjoint initialized records of the requested type.
    unsafe {
        let process = GetCurrentProcess();
        assert_ne!(
            GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user),
            0
        );
        assert_ne!(GetProcessHandleCount(process, &mut handles), 0);
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    ((ticks(kernel) + ticks(user)) / 10, handles)
}
impl Session {
    pub(super) fn new() -> Self {
        let pairs = std::env::var("CK_SESSION_PAIRS").map_or(1, |s| s.parse::<usize>().unwrap());
        assert!((1..=240).contains(&pairs));
        Self {
            pairs,
            completed: 0,
            start: None,
            previous: None,
        }
    }
    pub(super) fn extra_ticks(&self) -> usize {
        (self.pairs - 1) * 150
    }
    pub(super) fn route(&self) -> usize {
        self.completed
    }
    pub(super) fn begin(&mut self, pass: usize) {
        assert_eq!(self.completed % 2, pass);
        if self.pairs == 1 {
            return;
        }
        let (cpu, handles) = resources();
        let now = Instant::now();
        if self.start.is_none() {
            self.start = Some(now);
            println!(
                "p1_identity,{},{}",
                env!("CARGO_PKG_VERSION"),
                env!("CK_BUILD_TARGET")
            );
            #[cfg(unix)]
            println!("session_platform,{}", std::env::consts::OS);
            println!(
                "session_start,{},{},{}",
                std::process::id(),
                self.pairs,
                handles
            );
        }
        self.previous = Some((now, cpu));
    }
    pub(super) fn send(&self, stage: usize, key: &'static str, w: &mut Window) {
        let run = self.completed + 1;
        let measure = self.pairs > 1;
        w.on_next_frame(move |w, cx: &mut App| {
            let at = Instant::now();
            route_key(key, w, cx);
            if measure {
                let dispatch = at.elapsed().as_micros();
                w.on_next_frame(move |_, _| {
                    println!(
                        "session_key,{run},{stage},{dispatch},{}",
                        at.elapsed().as_micros()
                    );
                });
                w.refresh();
            }
        });
    }
    pub(super) fn finish(&mut self) -> bool {
        self.completed += 1;
        if let Some(start) = self.start {
            let (last, before) = self.previous.take().unwrap();
            let (cpu, handles) = resources();
            let now = Instant::now();
            #[cfg(unix)]
            println!(
                "session_unix,{},{},{},{},{}",
                self.completed,
                now.duration_since(start).as_micros(),
                now.duration_since(last).as_micros(),
                cpu - before,
                handles
            );
            #[cfg(windows)]
            let mem = tree_bench::memory();
            #[cfg(windows)]
            println!(
                "session_route,{},{},{},{},{},{},{},{}",
                self.completed,
                now.duration_since(start).as_micros(),
                now.duration_since(last).as_micros(),
                cpu - before,
                mem.WorkingSetSize,
                mem.PrivateUsage,
                mem.PeakWorkingSetSize,
                handles
            );
        }
        self.completed == 2 * self.pairs
    }
}

// The route permits exactly one changed task. Do not copy any extra files
// into the disposable vaults reserved for the external reader.
pub(super) fn check_route(
    route: &std::path::Path,
    originals: &std::path::Path,
    files: &[&str],
    changed: &str,
    checked: &str,
) {
    use std::{fs, path::Path};
    let mut count = 0;
    for dir in ["", "Архив", "Проекты"] {
        let folder = route.join(dir);
        assert!(folder.symlink_metadata().unwrap().is_dir());
        for entry in fs::read_dir(folder).unwrap() {
            let item = entry.unwrap();
            let kind = item.file_type().unwrap();
            if kind.is_dir() {
                assert!(
                    dir.is_empty()
                        && matches!(item.file_name().to_str(), Some("Архив" | "Проекты"))
                );
            } else {
                assert!(kind.is_file());
                count += 1;
            }
        }
    }
    assert_eq!(count, files.len());
    for &file in files {
        let path = route.join(Path::new(file));
        assert!(path.symlink_metadata().unwrap().is_file());
        let bytes = if file == changed {
            checked.as_bytes().to_vec()
        } else {
            fs::read(originals.join(file)).unwrap()
        };
        assert_eq!(fs::read(path).unwrap(), bytes, "{file}");
    }
}

impl Session {
    pub(super) fn preserve_pair(
        &self,
        lab: &std::path::Path,
        originals: &std::path::Path,
        files: &[&str],
    ) {
        use std::{fs, path::Path};
        let Ok(id) = std::env::var("CK_P1_RUN") else {
            return;
        };
        assert!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let checks = root.join("target/checks");
        fs::create_dir_all(&checks).unwrap();
        assert_eq!(checks.canonicalize().unwrap(), checks);
        let run = checks.join(&id);
        fs::create_dir(&run).unwrap();
        for (name, source) in [
            ("control", originals.to_path_buf()),
            (
                "keyboard",
                lab.join(format!("route-{}", self.completed - 2)),
            ),
            ("click", lab.join(format!("route-{}", self.completed - 1))),
        ] {
            let dest = run.join(name);
            fs::create_dir(&dest).unwrap();
            for &file in files {
                let input = source.join(file);
                let output = dest.join(file);
                assert!(input.symlink_metadata().unwrap().is_file());
                fs::create_dir_all(output.parent().unwrap()).unwrap();
                fs::copy(input, output).unwrap();
            }
        }
        fs::write(run.join("p1-version"), env!("CARGO_PKG_VERSION")).unwrap();
        println!("P1 copies {id}");
    }
}
