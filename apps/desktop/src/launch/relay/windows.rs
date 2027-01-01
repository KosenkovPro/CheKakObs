use super::*;
use raw_window_handle::RawWindowHandle;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
pub(super) type Handle = isize;
pub(super) type Client = NamedPipeClient;
pub(super) type Server = NamedPipeServer;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenStatistics},
    System::{
        Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId},
        Threading::{
            OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
    },
    UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, EnumWindows, GetPropW, GetWindowThreadProcessId, RemovePropW,
        SetPropW,
    },
};

// A startup may move from a worker to the UI thread, so use a semaphore
// rather than a thread-owned mutex.
pub(crate) struct Lease(OwnedHandle);
impl Drop for Lease {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading::ReleaseSemaphore;
        // SAFETY: constructed only after acquiring one permit on this semaphore.
        unsafe {
            ReleaseSemaphore(self.0.as_raw_handle(), 1, std::ptr::null_mut());
        }
    }
}

pub(super) fn acquire_until(key: &[u8; 32], cancelled: impl Fn() -> bool) -> Result<Lease, String> {
    use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};
    let handle = semaphore("Start", key)?;
    for _ in 0..150 {
        if cancelled() {
            return Err(CANCELLED.into());
        }
        // SAFETY: the owned handle is live for the complete wait.
        match unsafe { WaitForSingleObject(handle.as_raw_handle(), 100) } {
            WAIT_OBJECT_0 => return Ok(Lease(handle)),
            windows_sys::Win32::Foundation::WAIT_TIMEOUT => continue,
            _ => return Err(LOCK_FAILED.into()),
        }
    }
    Err(LOADING.into())
}

pub(super) fn reserve(key: &[u8; 32]) -> Result<Lease, String> {
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::WaitForSingleObject,
    };
    let handle = semaphore("Vault", key)?;
    // SAFETY: the owned handle is live. A failed acquisition never owns a permit.
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } {
        WAIT_OBJECT_0 => Ok(Lease(handle)),
        WAIT_TIMEOUT => Err(ALREADY_OPEN.into()),
        _ => Err(LOCK_FAILED.into()),
    }
}

fn semaphore(scope: &str, key: &[u8; 32]) -> Result<OwnedHandle, String> {
    use windows_sys::Win32::System::Threading::CreateSemaphoreW;
    let mut name: Vec<u16> = format!(
        r"Local\CheKakObs-{scope}-{}",
        crate::mcp_session::digest_hex(&format!("{key:?}"))
    )
    .encode_utf16()
    .collect();
    name.push(0);
    // SAFETY: the UTF-16 name is terminated. The handle is owned until release or timeout.
    unsafe {
        let raw = CreateSemaphoreW(std::ptr::null(), 1, 1, name.as_ptr());
        if raw.is_null() {
            return Err(LOCK_FAILED.into());
        }
        Ok(OwnedHandle::from_raw_handle(raw))
    }
}

fn endpoint(pid: u32) -> String {
    format!(r"\\.\pipe\CheKakObs-launch-1-{pid}")
}
fn marker() -> Vec<u16> {
    let profile = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("HOME"))
        .unwrap_or_default();
    let hash = crate::mcp_session::digest_hex(&profile.to_string_lossy());
    format!("CheKakObs-launch-1-{hash}\0")
        .encode_utf16()
        .collect()
}

// Require the same installed binary and Windows logon session on both ends.
fn identity(pid: u32) -> Option<(Vec<u16>, u32, i32)> {
    // SAFETY: each successful handle acquisition is transferred to OwnedHandle once.
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let process = OwnedHandle::from_raw_handle(p);
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut len) == 0
        {
            return None;
        }
        path.truncate(len as usize);
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut info = std::mem::MaybeUninit::<TOKEN_STATISTICS>::uninit();
        let size = std::mem::size_of::<TOKEN_STATISTICS>() as u32;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenStatistics,
            info.as_mut_ptr().cast(),
            size,
            &mut len,
        ) == 0
            || len != size
        {
            return None;
        }
        let auth = info.assume_init().AuthenticationId;
        Some((path, auth.LowPart, auth.HighPart))
    }
}
pub(super) fn peer(pipe: &impl AsRawHandle, expected: Option<u32>) -> bool {
    let mut pid = 0;
    // SAFETY: pipe stays alive across the synchronous query.
    let ok = unsafe {
        if expected.is_some() {
            GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid)
        } else {
            GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid)
        }
    };
    ok != 0
        && pid != std::process::id()
        && expected.is_none_or(|id| id == pid)
        && identity(pid).is_some_and(|id| Some(id) == identity(std::process::id()))
}

struct Discovery {
    property: Vec<u16>,
    pids: Vec<u32>,
}
unsafe extern "system" fn discover(hwnd: HWND, data: LPARAM) -> i32 {
    // SAFETY: EnumWindows calls synchronously, with our exclusive Discovery pointer.
    let list = unsafe { &mut *(data as *mut Discovery) };
    let mut pid = 0;
    unsafe {
        if !GetPropW(hwnd, list.property.as_ptr()).is_null() {
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != 0 && pid != std::process::id() && !list.pids.contains(&pid) {
                list.pids.push(pid);
            }
        }
    }
    1
}

pub(super) fn candidates() -> Result<Vec<u32>, String> {
    let mut list = Discovery {
        property: marker(),
        pids: Vec::new(),
    };
    // SAFETY: list outlives the synchronous enumeration.
    unsafe { EnumWindows(Some(discover), (&mut list as *mut Discovery) as LPARAM) };

    let own = identity(std::process::id());
    list.pids
        .retain(|pid| identity(*pid).is_some_and(|id| Some(id) == own));
    Ok(list.pids)
}
pub(super) async fn connect(pid: u32) -> io::Result<Option<Client>> {
    ClientOptions::new().open(endpoint(pid)).map(Some)
}
pub(super) fn activate(pid: u32) {
    // SAFETY: allow activation of the verified receiving process only.
    unsafe { AllowSetForegroundWindow(pid) };
}
fn listen() -> io::Result<async_channel::Receiver<Message>> {
    let (tx, rx) = async_channel::bounded(16);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let name = endpoint(std::process::id());
    let mut listener = {
        let _enter = rt.enter();
        ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create(&name)?
    };
    std::thread::Builder::new()
        .name("ckobs-launch".into())
        .spawn(move || {
            rt.block_on(async move {
                let permits = Arc::new(tokio::sync::Semaphore::new(16));
                while !tx.is_closed() {
                    let Ok(result) = timeout(Duration::from_secs(1), listener.connect()).await
                    else {
                        continue;
                    };
                    let connected = result.is_ok();
                    let Ok(next) = ServerOptions::new()
                        .reject_remote_clients(true)
                        .create(&name)
                    else {
                        break;
                    };
                    let pipe = std::mem::replace(&mut listener, next);
                    if !connected {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    }
                    if let Ok(permit) = permits.clone().try_acquire_owned() {
                        let tx = tx.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let _ = timeout(WAIT * 3, serve(pipe, tx)).await;
                        });
                    }
                }
            });
        })?;
    Ok(rx)
}

#[derive(Default)]
pub(super) struct Presence {
    marked: bool,
}

pub(super) fn register(
    presence: &mut Presence,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> Option<(async_channel::Receiver<Message>, isize)> {
    let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(w) else {
        return None;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return None;
    };
    let hwnd = handle.hwnd.get();
    let prop = marker();
    // Keep the marker while reconnecting. Another process must report busy
    // instead of opening the same vault again during the outage.
    // SAFETY: this window is live on the owning GPUI thread. The property is a flag only.
    if !presence.marked || unsafe { GetPropW(hwnd as HWND, prop.as_ptr()).is_null() } {
        if unsafe { SetPropW(hwnd as HWND, prop.as_ptr(), 1usize as _) } == 0 {
            return None;
        }
        if !presence.marked {
            presence.marked = true;
            cx.on_release(move |_: &mut Desk, _| unsafe {
                RemovePropW(hwnd as HWND, prop.as_ptr());
            })
            .detach();
        }
    }
    Some((listen().ok()?, hwnd))
}
pub(super) fn restore(&hwnd: &Handle) {
    // Restore a minimized main window before GPUI focuses the target.
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, ShowWindowAsync};
    // SAFETY: this update belongs to the live main HWND.
    unsafe {
        if IsIconic(hwnd as HWND) != 0 {
            ShowWindowAsync(hwnd as HWND, SW_RESTORE);
        }
    }
}
