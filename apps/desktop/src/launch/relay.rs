//! Local Windows launch routing. Discovery never carries command contents.
//! Reparse the command at the destination and preserve all normal UI prompts.
use super::{Context, Desk, Request, Window};
use raw_window_handle::RawWindowHandle;
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions},
    sync::oneshot,
    time::timeout,
};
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

const LIMIT: usize = 256 * 1024;
const WAIT: Duration = Duration::from_secs(3);
const BUSY: &str = "Окно CheKakObs не ответило. Проверьте открытые окна и повторите команду.";
const UNCERTAIN: &str =
    "Подтверждение не получено. Проверьте открытое окно перед повторной отправкой.";
type Keys = Vec<[u8; 32]>;
enum Message {
    Probe(Keys, oneshot::Sender<Option<Arc<()>>>),
    Launch(Arc<()>, Request, oneshot::Sender<bool>),
}

fn isolated() -> bool {
    cfg!(test)
        || ["CK_BENCH", "CK_TABS"]
            .iter()
            .any(|key| std::env::var_os(key).is_some())
}

// Hold this only until the first frame. Different vaults can start concurrently.
pub(crate) struct Startup(OwnedHandle);
impl Drop for Startup {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading::ReleaseSemaphore;
        // SAFETY: constructed only after acquiring one permit on this semaphore.
        unsafe {
            ReleaseSemaphore(self.0.as_raw_handle(), 1, std::ptr::null_mut());
        }
    }
}

pub(super) fn acquire(req: &Request, folder: &Path) -> Result<Option<Startup>, String> {
    acquire_until(req, folder, || false)
}

fn acquire_until(
    req: &Request,
    folder: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<Option<Startup>, String> {
    use windows_sys::Win32::{
        Foundation::WAIT_OBJECT_0,
        System::Threading::{CreateSemaphoreW, WaitForSingleObject},
    };
    if isolated() {
        return Ok(None);
    }
    let keys = req.window_keys(Some(folder))?;
    let key = keys.first().ok_or("Недоступная папка")?;
    let mut name: Vec<u16> = format!(
        r"Local\CheKakObs-Start-{}",
        crate::mcp_session::digest_hex(&format!("{key:?}"))
    )
    .encode_utf16()
    .collect();
    name.push(0);
    // SAFETY: the UTF-16 name is terminated. The handle is owned until release or timeout.
    unsafe {
        let raw = CreateSemaphoreW(std::ptr::null(), 1, 1, name.as_ptr());
        if raw.is_null() {
            return Err("Не удалось согласовать запуск окна".into());
        }
        let handle = OwnedHandle::from_raw_handle(raw);
        for _ in 0..150 {
            if cancelled() {
                return Err("Открытие отменено".into());
            }
            match WaitForSingleObject(handle.as_raw_handle(), 100) {
                WAIT_OBJECT_0 => return Ok(Some(Startup(handle))),
                windows_sys::Win32::Foundation::WAIT_TIMEOUT => continue,
                _ => return Err("Не удалось согласовать запуск окна".into()),
            }
        }
        Err("Другое окно ещё открывает папку. Повторите команду после загрузки.".into())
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
fn peer(pipe: &impl AsRawHandle, expected: Option<u32>) -> bool {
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

async fn probe(pid: u32, keys: Arc<Keys>) -> io::Result<Option<(u32, NamedPipeClient)>> {
    let mut client = ClientOptions::new().open(endpoint(pid))?;
    if !peer(&client, Some(pid)) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    client.write_u16(keys.len() as u16).await?;
    for key in keys.iter() {
        client.write_all(key).await?;
    }
    match client.read_u8().await? {
        1 => Ok(Some((pid, client))),
        0 => Ok(None),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

pub(super) fn forward(
    req: &Request,
    folder: Option<&Path>,
    args: &[String],
) -> Result<bool, String> {
    forward_until(req, folder, args, || false)
}

pub(crate) enum Switch {
    Focused,
    Local(Option<Startup>),
}

pub(crate) fn switch(folder: &Path, cancelled: impl Fn() -> bool) -> Result<Switch, String> {
    let args = ["open".to_owned()];
    let req = Request::cli(&args)?;
    let guard = acquire_until(&req, folder, &cancelled)?;
    if forward_until(&req, Some(folder), &args, cancelled)? {
        Ok(Switch::Focused)
    } else {
        Ok(Switch::Local(guard))
    }
}

fn forward_until(
    req: &Request,
    folder: Option<&Path>,
    args: &[String],
    cancelled: impl Fn() -> bool,
) -> Result<bool, String> {
    if isolated() {
        return Ok(false);
    }
    let keys = Arc::new(req.window_keys(folder)?);
    if keys.is_empty() {
        return Ok(false);
    }
    let mut list = Discovery {
        property: marker(),
        pids: Vec::new(),
    };
    // SAFETY: list outlives the synchronous enumeration.
    unsafe { EnumWindows(Some(discover), (&mut list as *mut Discovery) as LPARAM) };
    if list.pids.is_empty() {
        return Ok(false);
    }
    if list.pids.len() > 64 {
        return Err(BUSY.into());
    }
    let bytes = serde_json::to_vec(args).map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err("Слишком длинная команда".into());
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let mut tasks=tokio::task::JoinSet::new();
        for pid in list.pids{
            if identity(pid).is_some_and(|id|Some(id)==identity(std::process::id())){
                tasks.spawn(probe(pid,keys.clone()));
            }
        }
        let mut matched=None;
        let mut unknown=false;
        let complete=timeout(WAIT,async{
            while let Some(answer)=tasks.join_next().await{
                match answer {
                    Ok(Ok(Some(target))) if matched.is_none()=>matched=Some(target),
                    Ok(Ok(Some(_)))=>return false,
                    Ok(Ok(None))=>(),
                    _=>unknown=true,
                }
            }
            true
        }).await;
        if matches!(complete,Ok(false)) {
            return if folder.is_none(){Ok(false)}else{Err("Одна папка открыта в нескольких окнах. Закройте лишнее окно и повторите команду.".into())};
        }
        if complete.is_err() || unknown {return Err(BUSY.into());}
        let Some((pid,mut channel))=matched else{return Ok(false)};
        if cancelled(){return Err("Открытие отменено".into());}
        // SAFETY: allow activation of the verified receiving process only.
        unsafe{AllowSetForegroundWindow(pid)};
        let result=timeout(WAIT,async{
            channel.write_u32(bytes.len() as u32).await?;
            channel.write_all(&bytes).await?;
            let ack=channel.read_u8().await?;
            channel.write_u8(1).await?;
            Ok::<_,io::Error>(ack)
        }).await;
        match result {
            Ok(Ok(1))=>Ok(true),
            Ok(Ok(0))=>Err("Окно занято или хранилище изменилось. Повторите команду.".into()),
            _=>Err(UNCERTAIN.into())
        }
    })
}

async fn serve(mut pipe: NamedPipeServer, tx: async_channel::Sender<Message>) -> io::Result<()> {
    if !peer(&pipe, None) {
        return Ok(());
    }
    let count = pipe.read_u16().await?;
    if !(1..=256).contains(&count) {
        return Ok(());
    }
    let mut keys = vec![[0u8; 32]; count as usize];
    for key in &mut keys {
        pipe.read_exact(key).await?;
    }
    let (answer, rx) = oneshot::channel();
    if tx.try_send(Message::Probe(keys, answer)).is_err() {
        return Ok(());
    }
    let Ok(result) = rx.await else { return Ok(()) };
    pipe.write_u8(result.is_some() as u8).await?;
    let Some(session) = result else {
        // Keep the handle alive until the peer consumes the response.
        let _ = pipe.read_u8().await;
        return Ok(());
    };
    let len = pipe.read_u32().await? as usize;
    if !(1..=LIMIT).contains(&len) {
        return Ok(());
    }
    let mut data = vec![0; len];
    pipe.read_exact(&mut data).await?;
    let Ok(args) = serde_json::from_slice::<Vec<String>>(&data) else {
        return Ok(());
    };
    let Ok(Some(req)) = super::parse_request(&args) else {
        return Ok(());
    };
    let (answer, rx) = oneshot::channel();
    if tx.try_send(Message::Launch(session, req, answer)).is_err() {
        return Ok(());
    }
    pipe.write_u8(rx.await.unwrap_or(false) as u8).await?;
    let _ = pipe.read_u8().await;
    Ok(())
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
                    let connected = listener.connect().await.is_ok();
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

pub(crate) fn attach(w: &mut Window, cx: &mut Context<Desk>) {
    if isolated() {
        return;
    }
    let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(w) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = handle.hwnd.get();
    let Ok(rx) = listen() else { return };
    let prop = marker();
    // SAFETY: this window is live on the owning GPUI thread. The property is a flag only.
    if unsafe { SetPropW(hwnd as HWND, prop.as_ptr(), 1usize as _) } == 0 {
        return;
    }
    cx.on_release(move |_: &mut Desk, _| unsafe {
        RemovePropW(hwnd as HWND, prop.as_ptr());
    })
    .detach();
    let main = w.window_handle();
    cx.spawn_in(w, async move |this, cx| {
        while let Ok(message) = rx.recv().await {
            if main
                .update(cx, |_, w, cx| {
                    this.update(cx, |desk, cx| match message {
                        Message::Probe(keys, answer) => {
                            let _ = answer.send(
                                desk.v
                                    .matches_window_keys(&keys)
                                    .then(|| desk.vault_session.clone()),
                            );
                        }
                        Message::Launch(id, request, answer) => {
                            let ready = Arc::ptr_eq(&id, &desk.vault_session)
                                && desk.v.name().is_some()
                                && !desk.mcp_dialog_open()
                                && !desk.recovery_in_progress()
                                && !desk.jump_busy(cx);
                            if answer.send(ready).is_err() || !ready {
                                return;
                            }
                            // Restore a minimized main window before GPUI focuses the target.
                            use windows_sys::Win32::UI::WindowsAndMessaging::{
                                IsIconic, SW_RESTORE, ShowWindowAsync,
                            };
                            // SAFETY: this update belongs to the live main HWND.
                            unsafe {
                                if IsIconic(hwnd as HWND) != 0 {
                                    ShowWindowAsync(hwnd as HWND, SW_RESTORE);
                                }
                            }
                            if let Err(message) = desk.system_request(request, w, cx) {
                                desk.status = message;
                            }
                            cx.notify();
                        }
                    })
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}
