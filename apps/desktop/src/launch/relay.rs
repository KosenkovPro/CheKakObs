//! Route a launch to a matching vault. Only send arguments after a unique match.
//! Reparse the command at the destination and preserve all normal UI prompts.
use super::{Context, Desk, Request, Window};
use std::{io, path::Path, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::oneshot,
    time::timeout,
};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use self::windows as transport;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
use self::unix as transport;
pub(crate) use transport::Lease;
use transport::peer;

/// The gate serializes discovery through the first frame. The lease stays
/// with the vault even when the listener is not discoverable.
pub(super) struct Pending {
    gate: Lease,
    key: [u8; 32],
}
pub(crate) struct Startup {
    pub(crate) gate: Lease,
    pub(crate) lease: Lease,
}

const ALREADY_OPEN: &str =
    "Хранилище уже открыто, но окно не ответило. Переключитесь в него и повторите команду.";

impl Pending {
    pub(super) fn reserve(self) -> Result<Startup, String> {
        let lease = transport::reserve(&self.key)?;
        Ok(Startup {
            gate: self.gate,
            lease,
        })
    }
}

pub(super) const LIMIT: usize = 256 * 1024;

pub(super) fn encode(args: &[String]) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(args).map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err("Слишком длинная команда".into());
    }
    Ok(bytes)
}

const WAIT: Duration = Duration::from_secs(3);
const BUSY: &str = "Окно CheKakObs не ответило. Проверьте открытые окна и повторите команду.";
const UNCERTAIN: &str =
    "Подтверждение не получено. Проверьте открытое окно перед повторной отправкой.";
const CANCELLED: &str = "Открытие отменено";
const LOCK_FAILED: &str = "Не удалось согласовать запуск окна";
const LOADING: &str = "Другое окно ещё открывает папку. Повторите команду после загрузки.";
const DUPLICATE: &str =
    "Одна папка открыта в нескольких окнах. Закройте лишнее окно и повторите команду.";
const CHANGED: &str = "Окно занято или хранилище изменилось. Повторите команду.";

pub(crate) fn message(error: String, lang: vault::UiLanguage) -> String {
    if lang == vault::UiLanguage::Ru {
        return error;
    }
    match error.as_str() {
        ALREADY_OPEN => "The vault is already open but its window did not respond. Switch to that window and try again.",
        BUSY => "CheKakObs did not respond. Check the open windows and try again.",
        UNCERTAIN => "No confirmation received. Check the open window before sending the command again.",
        CANCELLED => "Opening cancelled",
        LOCK_FAILED => "Could not reserve a window for this vault",
        LOADING => "Another window is opening this folder. Try again when it finishes loading.",
        DUPLICATE => "This folder is open in multiple windows. Close the duplicate and try again.",
        CHANGED => "The window is busy or the vault has changed. Try again.",
        _ => return error,
    }.into()
}

type Keys = Vec<[u8; 32]>;
mod active;
mod focus;
pub(crate) use active::worker as active_worker;
pub(crate) use focus::Focus;

enum Message {
    Focus(oneshot::Sender<Option<focus::Stamp>>),
    Active(
        Arc<()>,
        [u8; 32],
        bool,
        oneshot::Sender<crate::workspace_snapshot::Reply>,
    ),
    Probe(Keys, oneshot::Sender<Option<(usize, Arc<()>)>>),
    Launch(Arc<()>, Box<Request>, oneshot::Sender<bool>),
}

fn isolated() -> bool {
    cfg!(test)
        || ["CK_BENCH", "CK_TABS"]
            .iter()
            .any(|key| std::env::var_os(key).is_some())
}

pub(super) fn acquire(req: &Request, folder: &Path) -> Result<Option<Pending>, String> {
    acquire_until(req, folder, || false)
}

fn acquire_until(
    req: &Request,
    folder: &Path,
    cancelled: impl Fn() -> bool,
) -> Result<Option<Pending>, String> {
    if isolated() {
        return Ok(None);
    }
    let keys = req.window_keys(Some(folder))?;
    let key = *keys.first().ok_or("Недоступная папка")?;
    let gate = transport::acquire_until(&key, cancelled)?;
    Ok(Some(Pending { gate, key }))
}

// Only the winning client receives the command. A tie at a shallower
// ancestor is irrelevant once a more specific open vault has answered.
fn winner(ranks: &[Option<usize>]) -> Result<Option<usize>, ()> {
    if ranks.len() <= 1 {
        return Ok((!ranks.is_empty()).then_some(0));
    }
    if ranks.contains(&None) {
        return Err(()); // Legacy listener, unknown depth.
    }
    let best = ranks.iter().max().ok_or(())?;
    let mut hits = ranks.iter().enumerate().filter(|(_, rank)| *rank == best);
    let (index, _) = hits.next().ok_or(())?;
    hits.next().is_none().then_some(Some(index)).ok_or(())
}

async fn probe(
    pid: u32,
    keys: Arc<Keys>,
) -> io::Result<Option<(Option<usize>, u32, transport::Client)>> {
    let Some(mut client) = transport::connect(pid).await? else {
        return Ok(None);
    };
    if !peer(&client, Some(pid)) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    client.write_u16(keys.len() as u16).await?;
    for key in keys.iter() {
        client.write_all(key).await?;
    }
    match client.read_u8().await? {
        1 => Ok(Some(((keys.len() == 1).then_some(0), pid, client))),
        2 if keys.len() > 1 => {
            let index = usize::from(client.read_u16().await?);
            if index >= keys.len() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(Some((Some(index), pid, client)))
        }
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
    switch_request(folder, &req, &args, cancelled)
}

pub(crate) fn switch_request(
    folder: &Path,
    req: &Request,
    args: &[String],
    cancelled: impl Fn() -> bool,
) -> Result<Switch, String> {
    let guard = acquire_until(req, folder, &cancelled)?;
    if forward_until(req, Some(folder), args, cancelled)? {
        Ok(Switch::Focused)
    } else {
        Ok(Switch::Local(guard.map(Pending::reserve).transpose()?))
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
    forward_keys(req.window_keys(folder)?, folder.is_none(), args, cancelled)
}

pub(super) fn forward_event(keys: Keys, local: bool, args: &[String]) -> Result<bool, String> {
    if isolated() {
        return Ok(false);
    }
    forward_keys(keys, !local, args, || false)
}

async fn select_listener(
    pids: Vec<u32>,
    keys: Arc<Keys>,
    allow_picker: bool,
) -> Result<Option<(u32, transport::Client)>, String> {
    let mut tasks = tokio::task::JoinSet::new();

    for pid in pids {
        tasks.spawn(probe(pid, keys.clone()));
    }
    let mut matched = Vec::new();
    let mut unknown = false;
    let complete = timeout(WAIT, async {
        while let Some(answer) = tasks.join_next().await {
            match answer {
                Ok(Ok(Some(target))) => matched.push(target),
                Ok(Ok(None)) => (),
                _ => unknown = true,
            }
        }
    })
    .await;
    if complete.is_err() || unknown {
        return Err(BUSY.into());
    }
    let ranks = matched.iter().map(|m| m.0).collect::<Vec<_>>();
    let index = match winner(&ranks) {
        Ok(Some(i)) => i,
        Ok(None) => return Ok(None),
        Err(()) if allow_picker => return Ok(None),
        Err(()) => return Err(DUPLICATE.into()),
    };
    let (_, pid, channel) = matched.swap_remove(index);
    drop(matched);
    Ok(Some((pid, channel)))
}

fn forward_keys(
    keys: Keys,
    allow_picker: bool,
    args: &[String],
    cancelled: impl Fn() -> bool,
) -> Result<bool, String> {
    let keys = Arc::new(keys);
    if keys.is_empty() {
        return Ok(false);
    }

    let pids = transport::candidates()?;
    if pids.is_empty() {
        return Ok(false);
    }
    if pids.len() > 64 {
        return Err(BUSY.into());
    }
    let bytes = encode(args)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async move {
        let Some((pid, mut channel)) = select_listener(pids, keys, allow_picker).await? else {
            return Ok(false);
        };
        if cancelled() {
            return Err(CANCELLED.into());
        }

        transport::activate(pid);
        let result = timeout(WAIT, async {
            channel.write_u32(bytes.len() as u32).await?;
            channel.write_all(&bytes).await?;
            let ack = channel.read_u8().await?;
            channel.write_u8(1).await?;
            Ok::<_, io::Error>(ack)
        })
        .await;
        match result {
            Ok(Ok(1)) => Ok(true),
            Ok(Ok(0)) => Err(CHANGED.into()),
            _ => Err(UNCERTAIN.into()),
        }
    })
}

async fn serve(mut pipe: transport::Server, tx: async_channel::Sender<Message>) -> io::Result<()> {
    if !peer(&pipe, None) {
        return Ok(());
    }
    let count = pipe.read_u16().await?;
    if count == 0 {
        return focus::respond(pipe, tx).await;
    }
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
    let Some((index, session)) = result else {
        pipe.write_u8(0).await?;
        // Keep the handle alive until the peer consumes the response.
        let _ = pipe.read_u8().await;
        return Ok(());
    };
    if count == 1 {
        pipe.write_u8(1).await?;
    } else {
        pipe.write_u8(2).await?;
        pipe.write_u16(index as u16).await?;
    }
    let len = pipe.read_u32().await? as usize;
    // Reserved lengths for document and workspace queries.
    if (len == 0 || len == u32::MAX as usize) && count == 1 {
        return active::respond(pipe, tx, session, len != 0).await;
    }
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
    if tx
        .try_send(Message::Launch(session, Box::new(req), answer))
        .is_err()
    {
        return Ok(());
    }
    pipe.write_u8(rx.await.unwrap_or(false) as u8).await?;
    let _ = pipe.read_u8().await;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Inactive,
    Listening,
    Retrying,
}

impl State {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Inactive => "inactive",
            Self::Listening => "listening",
            Self::Retrying => "retrying",
        }
    }
}

const MAX_RETRY: Duration = Duration::from_secs(30);

fn register(
    presence: &mut transport::Presence,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> Option<(
    async_channel::Receiver<Message>,
    transport::Handle,
    gpui::Subscription,
)> {
    let (rx, handle) = transport::register(presence, w, cx)?;
    // The listener must also stop if the window closes while no one connects.
    let weak = rx.downgrade();
    #[cfg(unix)]
    let cleanup = handle.clone();
    let close = cx.on_release(move |_: &mut Desk, _| {
        #[cfg(unix)]
        transport::release(cleanup);
        if let Some(rx) = weak.upgrade() {
            rx.close();
        }
    });
    Some((rx, handle, close))
}

pub(crate) fn attach(w: &mut Window, cx: &mut Context<Desk>) -> State {
    if isolated() {
        return State::Inactive;
    }
    let mut presence = transport::Presence::default();
    let mut connection = register(&mut presence, w, cx);
    let initial = if connection.is_some() {
        State::Listening
    } else {
        State::Retrying
    };
    let main = w.window_handle();
    cx.spawn_in(w, async move |this, cx| {
        let mut delay = Duration::from_secs(1);
        loop {
            if let Some((rx, handle, _close)) = connection.take() {
                let started = std::time::Instant::now();
                while let Ok(message) = rx.recv().await {
                    if main
                        .update(cx, |_, w, cx| {
                            this.update(cx, |desk, cx| match message {
                                Message::Focus(answer) => {
                                    let _ = answer.send(focus::snapshot(desk));
                                }
                                Message::Probe(keys, answer) => {
                                    let _ = answer.send(
                                        desk.v
                                            .window_key_index_with_id(
                                                &keys,
                                                &desk.workspace.uri_vault_id,
                                            )
                                            .map(|index| (index, desk.vault_session.clone())),
                                    );
                                }
                                Message::Active(id, key, list, answer) => {
                                    let _ =
                                        answer.send(active::current(desk, &id, &key, list, w, cx));
                                }
                                Message::Launch(id, request, answer) => {
                                    let ready = Arc::ptr_eq(&id, &desk.vault_session)
                                        && desk.v.name().is_some()
                                        && desk.opening_vault.is_none()
                                        && desk.explorer.can_accept(&request)
                                        && !desk.mcp_dialog_open()
                                        && !desk.recovery_in_progress()
                                        && !desk.jump_busy(cx);
                                    if answer.send(ready).is_err() || !ready {
                                        return;
                                    }

                                    transport::restore(&handle);
                                    if let Err(message) = desk.system_request(*request, None, w, cx)
                                    {
                                        desk.status = message;
                                    }
                                    cx.notify();
                                }
                            })
                        })
                        .ok()
                        .and_then(Result::ok)
                        .is_none()
                    {
                        return;
                    }
                }
                // Retry only registration. A request may already have reached
                // the UI even if its acknowledgement could not be delivered.
                if started.elapsed() >= MAX_RETRY {
                    delay = Duration::from_secs(1);
                }
                if this
                    .update(cx, |desk, cx| {
                        desk.launch_relay = State::Retrying;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            cx.background_executor().timer(delay).await;
            delay = (delay * 2).min(MAX_RETRY);
            let Ok(Ok(next)) = main.update(cx, |_, w, cx| {
                this.update(cx, |desk, cx| {
                    let next = register(&mut presence, w, cx);
                    if next.is_some() {
                        desk.launch_relay = State::Listening;
                        cx.notify();
                    }
                    next
                })
            }) else {
                return;
            };
            connection = next;
        }
    })
    .detach();
    initial
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_vault_routing_requires_a_unique_deepest_match() {
        assert_eq!(winner(&[]), Ok(None));
        assert_eq!(winner(&[Some(2), Some(2), Some(3)]), Ok(Some(2)));
        assert_eq!(winner(&[Some(3), Some(1)]), Ok(Some(0)));
        assert_eq!(winner(&[Some(2), Some(3), Some(3)]), Err(()));
        assert_eq!(winner(&[None, Some(3)]), Err(()));
        assert_eq!(winner(&[None]), Ok(Some(0)));
    }

    #[test]
    fn vault_lease_survives_startup_and_does_not_block_another_vault() {
        let dir = tempfile::tempdir().unwrap();
        let request = Request::cli(&["open".into()]).unwrap();
        let first = request.window_keys(Some(dir.path())).unwrap()[0];
        let mut other = first;
        // A collision in the short Unix startup slot must not matter here.
        other[31] ^= 1;
        let reserve = |key: &[u8; 32]| {
            #[cfg(unix)]
            {
                transport::reserve_in(dir.path(), key)
            }
            #[cfg(windows)]
            {
                transport::reserve(key)
            }
        };
        let lease = reserve(&first).unwrap();
        let separate = reserve(&other).unwrap();
        assert_eq!(reserve(&first).err().as_deref(), Some(ALREADY_OPEN));
        drop(lease);
        let reopened = reserve(&first).unwrap();
        assert_eq!(reserve(&other).err().as_deref(), Some(ALREADY_OPEN));
        drop((reopened, separate));
    }
}
