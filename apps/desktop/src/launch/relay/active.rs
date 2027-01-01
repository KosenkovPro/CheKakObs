//! Read-only request on the authenticated desktop channel. Never activate
//! a window or forward commands, text, URLs or draft buffers.
use super::*;
use crate::workspace_snapshot::{MAX_REPLY, Reply};

pub(super) fn current(
    d: &mut Desk,
    id: &Arc<()>,
    key: &[u8; 32],
    list: bool,
    w: &Window,
    cx: &mut Context<Desk>,
) -> Reply {
    if !Arc::ptr_eq(id, &d.vault_session)
        || !d.v.matches_root_key(key)
        || d.opening_vault.is_some()
        || d.move_progress.is_some()
    {
        return Reply::Unavailable;
    }
    if list {
        return d.cli_tabs(w, cx);
    }
    if let Some(window) = d.cli_focus.child() {
        if let Some(tab) = d.graph_editor_note(Some(window)) {
            return Reply::Selected {
                path: tab.n.path.clone(),
                view: None,
            };
        }
        if let Some((path, link)) = d.files_out.iter().find(|(_, link)| link.window == window) {
            let child = link.view.read(cx);
            if child.active_file_path().as_ref() != Some(path) {
                return Reply::Unavailable;
            }
            let view = child
                .base
                .as_ref()
                .filter(|b| &b.path == path)
                .map(|b| b.index + 1);
            return Reply::Selected {
                path: path.clone(),
                view,
            };
        }
        if let Some((path, _)) = d
            .media_out
            .iter()
            .find(|(_, slot)| slot.window == Some(window))
        {
            return Reply::Selected {
                path: path.clone(),
                view: None,
            };
        }
        // Never substitute a main-window note for a focused non-document view.
        return Reply::Unavailable;
    }
    if d.empty_index().is_some() || d.graph.is_some() || d.web.active.is_some() {
        return Reply::Unavailable;
    }
    let Some(path) = d.reference_path() else {
        return Reply::Unavailable;
    };
    let view = d
        .base
        .as_ref()
        .filter(|b| b.path == path)
        .map(|b| b.index + 1);
    Reply::Selected { path, view }
}

pub(super) async fn respond(
    mut pipe: transport::Server,
    tx: async_channel::Sender<Message>,
    session: Arc<()>,
    list: bool,
) -> io::Result<()> {
    let mut key = [0; 32];
    pipe.read_exact(&mut key).await?;
    let (answer, rx) = oneshot::channel();
    if tx
        .try_send(Message::Active(session, key, list, answer))
        .is_err()
    {
        return Ok(());
    }
    let Ok(result) = rx.await else {
        return Ok(());
    };
    let bytes = serde_json::to_vec(&result)?;
    if bytes.len() > MAX_REPLY {
        return Ok(());
    }
    pipe.write_u32(bytes.len() as u32).await?;
    pipe.write_all(&bytes).await?;
    let _ = pipe.read_u8().await;
    Ok(())
}

async fn query(key: [u8; 32], list: bool) -> Result<Reply, String> {
    let pids = transport::candidates()?;
    if pids.len() > 64 {
        return Err(BUSY.into());
    }
    let Some((_, mut channel)) = select_listener(pids, Arc::new(vec![key]), false).await? else {
        // A live but unreachable owner must not be mistaken for an offline vault.
        let _lease = transport::reserve(&key)?;
        return Ok(Reply::Closed);
    };
    timeout(WAIT, async {
        channel.write_u32(if list { u32::MAX } else { 0 }).await?;
        channel.write_all(&key).await?;
        let n = channel.read_u32().await? as usize;
        if !(1..=MAX_REPLY).contains(&n) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = vec![0; n];
        channel.read_exact(&mut bytes).await?;
        channel.write_u8(1).await?;
        serde_json::from_slice(&bytes).map_err(io::Error::other)
    })
    .await
    .map_err(|_| BUSY)?
    .map_err(|_: io::Error| CHANGED.into())
}

pub(crate) fn worker() -> std::process::ExitCode {
    let run = || -> Result<(), String> {
        let mut args = std::env::args_os().skip(2);
        let root = args.next().ok_or(CHANGED)?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| BUSY)?;
        if root == "--focused-vault" && args.len() == 0 {
            let key = rt.block_on(super::focus::query())?;
            return serde_json::to_writer(std::io::stdout().lock(), &key).map_err(|_| BUSY.into());
        }
        let list = match args.next() {
            None => false,
            Some(flag) if flag == "--tabs" => true,
            _ => return Err(CHANGED.into()),
        };
        if args.next().is_some() || !Path::new(&root).is_absolute() {
            return Err(CHANGED.into());
        }
        let req = Request::cli(&["open".into()])?;
        let key = req.window_keys(Some(Path::new(&root)))?[0];
        let result = rt.block_on(query(key, list))?;
        serde_json::to_writer(std::io::stdout().lock(), &result).map_err(|_| BUSY.into())
    };
    if run().is_ok() {
        std::process::ExitCode::SUCCESS
    } else {
        std::process::ExitCode::FAILURE
    }
}
