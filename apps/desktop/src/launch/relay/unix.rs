use super::*;
use std::{
    fs::{self, File, TryLockError},
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
    path::PathBuf,
};
use tokio::net::{UnixListener, UnixStream};

pub(super) type Handle = Arc<Endpoint>;
pub(super) type Client = UnixStream;
pub(super) type Server = UnixStream;
pub(crate) struct Lease {
    _lock: File,
}

fn uid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}

#[cfg(target_os = "linux")]
mod display;

#[cfg(target_os = "macos")]
fn session() -> io::Result<String> {
    use objc2_security::{SessionGetInfo, callerSecuritySession, noSecuritySession};
    let mut id = noSecuritySession;
    // SAFETY: id is a writable SecuritySessionId. Attributes are optional.
    let status = unsafe { SessionGetInfo(callerSecuritySession, &mut id, std::ptr::null_mut()) };
    if status != 0 || id == noSecuritySession || id == callerSecuritySession {
        return Err(io::Error::other(format!(
            "Не удалось определить сеанс macOS ({status})"
        )));
    }
    Ok(format!("appkit:{id}"))
}

fn directory() -> io::Result<PathBuf> {
    // A terminal and the desktop launcher need not inherit the same X11
    // environment. Use the native session and retain profile separation.
    #[cfg(target_os = "linux")]
    let session = display::current();
    #[cfg(target_os = "macos")]
    let session = session()?;
    let home = std::env::var_os("HOME");
    let tag = crate::mcp_session::digest_hex(&format!("{session}:{home:?}"));
    let dir = PathBuf::from(format!("/tmp/ckobs-{}-{}", uid(), &tag[..16]));
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&dir)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e);
    }
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.uid() != uid() || meta.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir)
}

pub(super) fn reserve(key: &[u8; 32]) -> Result<Lease, String> {
    let dir = directory().map_err(|e| e.to_string())?;
    reserve_in(&dir, key)
}

pub(super) fn reserve_in(dir: &Path, key: &[u8; 32]) -> Result<Lease, String> {
    // Unlike the short-lived startup slots, a lifetime lock must use
    // the full vault identifier. Never unlink the inode used for flock.
    let id = crate::mcp_session::digest_hex(&format!("{key:?}"));
    let file = marker(&dir.join(format!("vault-{id}")), true).map_err(|e| e.to_string())?;
    match file.try_lock() {
        Ok(()) => Ok(Lease { _lock: file }),
        Err(TryLockError::WouldBlock) => Err(ALREADY_OPEN.into()),
        Err(TryLockError::Error(e)) => Err(e.to_string()),
    }
}

pub(super) fn acquire_until(key: &[u8; 32], cancelled: impl Fn() -> bool) -> Result<Lease, String> {
    let dir = directory().map_err(|e| e.to_string())?;
    let slot = dir.join(format!("start-{:02x}{:02x}", key[0], key[1]));
    let file = marker(&slot, true).map_err(|e| e.to_string())?;
    for _ in 0..150 {
        if cancelled() {
            return Err(CANCELLED.into());
        }
        match file.try_lock() {
            Ok(()) => return Ok(Lease { _lock: file }),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(100)),
            Err(TryLockError::Error(e)) => return Err(e.to_string()),
        }
    }
    Err(LOADING.into())
}

#[cfg(target_os = "linux")]
fn executable(pid: u32) -> Option<PathBuf> {
    fs::read_link(format!("/proc/{pid}/exe")).ok()
}

#[cfg(target_os = "macos")]
fn executable(pid: u32) -> Option<PathBuf> {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is writable for exactly the length passed to libproc.
    let len = unsafe {
        libc::proc_pidpath(
            pid.try_into().ok()?,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
        )
    };
    if len <= 0 {
        return None;
    }
    buf.truncate(len as usize);
    if buf.last() == Some(&0) {
        buf.pop();
    }
    Some(OsString::from_vec(buf).into())
}

fn same_app(pid: u32) -> bool {
    pid != std::process::id()
        && executable(pid).is_some_and(|path| Some(path) == executable(std::process::id()))
}

pub(super) fn peer(stream: &UnixStream, expected: Option<u32>) -> bool {
    let Ok(cred) = stream.peer_cred() else {
        return false;
    };
    cred.uid() == uid()
        && cred
            .pid()
            .and_then(|pid| u32::try_from(pid).ok())
            .is_some_and(|pid| expected.is_none_or(|id| id == pid) && same_app(pid))
}

// A process may need to rebind a missing socket. Keep discovery independent
// of it, but ignore unlocked files from a crash or a recycled PID.
#[derive(Default)]
pub(super) struct Presence(Option<(PathBuf, File)>);

fn marker(path: &Path, create: bool) -> io::Result<File> {
    let file = File::options()
        .write(true)
        .create(create)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.uid() != uid() || meta.nlink() != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

impl Presence {
    fn ensure(&mut self, path: PathBuf) -> io::Result<()> {
        if let Some((existing, file)) = &self.0
            && existing == &path
            && same_file(&path, file)
        {
            return Ok(());
        }
        let file = marker(&path, true)?;
        file.try_lock().map_err(io::Error::from)?;
        self.0 = Some((path, file));
        Ok(())
    }
}

fn same_file(path: &Path, file: &File) -> bool {
    matches!((path.symlink_metadata(), file.metadata()), (Ok(a), Ok(b))
        if a.dev() == b.dev() && a.ino() == b.ino())
}

impl Drop for Presence {
    fn drop(&mut self) {
        if let Some((path, file)) = &self.0
            && same_file(path, file)
        {
            let _ = fs::remove_file(path);
        }
    }
}

fn announced(path: &Path) -> io::Result<bool> {
    let file = match marker(path, false) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

pub(super) fn candidates() -> Result<Vec<u32>, String> {
    let entries = directory()
        .and_then(fs::read_dir)
        .map_err(|e| e.to_string())?;
    let mut pids = std::collections::BTreeSet::new();
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let Some((pid, ext @ ("sock" | "live"))) = name.to_str().and_then(|s| s.rsplit_once('.'))
        else {
            continue;
        };
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        if !pids.contains(&pid)
            && same_app(pid)
            && (ext == "sock" || announced(&entry.path()).map_err(|e| e.to_string())?)
        {
            pids.insert(pid);
            if pids.len() > 64 {
                return Err(BUSY.into());
            }
        }
    }
    Ok(pids.into_iter().collect())
}

pub(super) async fn connect(pid: u32) -> io::Result<Option<Client>> {
    let dir = directory()?;
    match UnixStream::connect(dir.join(format!("{pid}.sock"))).await {
        Ok(stream) => Ok(Some(stream)),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            if same_app(pid) && announced(&dir.join(format!("{pid}.live")))? {
                return Err(e);
            }
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

// system_request activates the window through GPUI.
pub(super) fn activate(_: u32) {}
pub(super) fn restore(_: &Handle) {}
pub(super) fn release(endpoint: Handle) {
    endpoint.remove();
}

pub(super) struct Endpoint {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl Endpoint {
    fn current(&self) -> bool {
        self.path.symlink_metadata().is_ok_and(|m| {
            m.file_type().is_socket()
                && m.uid() == uid()
                && m.dev() == self.dev
                && m.ino() == self.ino
        })
    }
    fn remove(&self) {
        if self.current() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.remove();
    }
}

pub(super) fn register(
    presence: &mut Presence,
    _: &mut Window,
    _: &mut Context<Desk>,
) -> Option<(async_channel::Receiver<Message>, Handle)> {
    let dir = directory().ok()?;
    let pid = std::process::id();
    let first = presence.0.is_none();
    presence.ensure(dir.join(format!("{pid}.live"))).ok()?;
    let path = dir.join(format!("{pid}.sock"));
    if let Ok(meta) = path.symlink_metadata() {
        // Only a first bind may need to remove a stale socket from a
        // previous process. On retry the original endpoint cleans itself up;
        // never unlink another socket installed at the same path.
        if !first || !meta.file_type().is_socket() || meta.uid() != uid() {
            return None;
        }
        fs::remove_file(&path).ok()?;
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let listener = {
        let _enter = rt.enter();
        UnixListener::bind(&path).ok()?
    };
    let meta = path.symlink_metadata().ok()?;
    let endpoint = Arc::new(Endpoint {
        path,
        dev: meta.dev(),
        ino: meta.ino(),
    });
    let handle = endpoint.clone();
    let (tx, rx) = async_channel::bounded(16);
    std::thread::Builder::new()
        .name("ckobs-launch".into())
        .spawn(move || {
            rt.block_on(async move {
                let permits = Arc::new(tokio::sync::Semaphore::new(16));
                let mut last_check = std::time::Instant::now();
                while !tx.is_closed() {
                    if last_check.elapsed() >= Duration::from_secs(1) {
                        if !endpoint.current() {
                            break;
                        }
                        last_check = std::time::Instant::now();
                    }
                    let Ok(incoming) = timeout(Duration::from_secs(1), listener.accept()).await
                    else {
                        continue;
                    };
                    let (pipe, _) = match incoming {
                        Ok(connection) => connection,
                        Err(e)
                            if matches!(
                                e.kind(),
                                io::ErrorKind::Interrupted | io::ErrorKind::ConnectionAborted
                            ) =>
                        {
                            continue;
                        }
                        Err(_) => break,
                    };
                    if let Ok(permit) = permits.clone().try_acquire_owned() {
                        let tx = tx.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let _ = timeout(WAIT * 3, serve(pipe, tx)).await;
                        });
                    }
                }
            });
        })
        .ok()?;
    Some((rx, handle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announcement_requires_a_live_lock_and_preserves_a_replaced_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("1.live");
        let mut presence = Presence::default();
        assert!(!announced(&path).unwrap());
        presence.ensure(path.clone()).unwrap();
        assert!(announced(&path).unwrap());
        presence.ensure(path.clone()).unwrap();
        fs::remove_file(&path).unwrap();
        fs::write(&path, "other").unwrap();
        assert!(!announced(&path).unwrap());
        drop(presence);
        assert_eq!(fs::read_to_string(path).unwrap(), "other");
    }

    #[test]
    fn listener_cleanup_keeps_replacement_socket() {
        use std::os::unix::net::UnixListener;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("2.sock");
        let _first = UnixListener::bind(&path).unwrap();
        let meta = path.symlink_metadata().unwrap();
        let endpoint = Endpoint {
            path: path.clone(),
            dev: meta.dev(),
            ino: meta.ino(),
        };
        assert!(endpoint.current());
        fs::rename(&path, dir.path().join("old.sock")).unwrap();
        let _other = UnixListener::bind(&path).unwrap();
        assert!(!endpoint.current());
        drop(endpoint);
        assert!(path.symlink_metadata().unwrap().file_type().is_socket());
    }
}
