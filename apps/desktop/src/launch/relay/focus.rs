//! Local CLI discovery. The peer has already passed the platform identity
//! check. No command, document name, root path or draft crosses this channel.
use super::*;
use gpui::AnyWindowHandle;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Default)]
pub(crate) struct Focus {
    stamp: Rc<Cell<u64>>,
    child: Rc<Cell<Option<AnyWindowHandle>>>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| d.as_nanos().try_into().ok())
        .unwrap_or_default()
}

impl Focus {
    pub(crate) fn new(w: &Window) -> Self {
        let focus = Self::default();
        if w.is_window_active() {
            focus.activated();
        }
        focus
    }

    pub(crate) fn activated(&self) {
        self.stamp.set(now());
        self.child.set(None);
    }

    pub(super) fn child(&self) -> Option<AnyWindowHandle> {
        self.child.get()
    }

    pub(crate) fn track<T: 'static>(&self, w: &mut Window, cx: &mut Context<T>) {
        let focus = self.clone();
        let mark = move |w: &Window| {
            if w.is_window_active() {
                focus.stamp.set(now());
                focus.child.set(Some(w.window_handle()));
            }
        };
        mark(w);
        cx.observe_window_activation(w, move |_, w, _| mark(w))
            .detach();
    }
}

pub(super) type Stamp = (u64, [u8; 32]);

pub(super) fn snapshot(d: &Desk) -> Option<Stamp> {
    if d.opening_vault.is_some() || d.move_progress.is_some() {
        return None;
    }
    let Some(key) = d.v.desktop_root_key() else {
        return Some((0, [0; 32]));
    };
    Some((d.cli_focus.stamp.get(), key))
}

pub(super) async fn respond(
    mut pipe: transport::Server,
    tx: async_channel::Sender<Message>,
) -> io::Result<()> {
    let (answer, rx) = oneshot::channel();
    tx.try_send(Message::Focus(answer))
        .map_err(|_| io::ErrorKind::WouldBlock)?;
    let (stamp, key) = rx.await.ok().flatten().ok_or(io::ErrorKind::WouldBlock)?;
    pipe.write_u64(stamp).await?;
    pipe.write_all(&key).await?;
    let _ = pipe.read_u8().await;
    Ok(())
}

async fn inspect(pid: u32) -> io::Result<(u32, Stamp)> {
    let mut pipe = transport::connect(pid)
        .await?
        .ok_or(io::ErrorKind::NotConnected)?;
    if !peer(&pipe, Some(pid)) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    pipe.write_u16(0).await?;
    let stamp = pipe.read_u64().await?;
    let mut key = [0; 32];
    pipe.read_exact(&mut key).await?;
    pipe.write_u8(1).await?;
    Ok((pid, (stamp, key)))
}

fn latest(mut rows: Vec<(u32, Stamp)>, clock: u64) -> Result<(u32, Stamp), String> {
    rows.retain(|(_, (_, key))| *key != [0; 32]);
    rows.sort_unstable_by_key(|(_, (stamp, _))| *stamp);
    let winner = rows.pop().ok_or(CHANGED)?;
    let (_, (stamp, key)) = winner;
    if stamp == 0 || stamp > clock || rows.iter().any(|(_, (s, k))| *s == stamp || *k == key) {
        return Err(CHANGED.into());
    }
    Ok(winner)
}

async fn discover() -> Result<(u32, Stamp), String> {
    let pids = transport::candidates()?;
    if pids.len() > 64 {
        return Err(BUSY.into());
    }
    let mut tasks = tokio::task::JoinSet::new();
    for pid in pids {
        tasks.spawn(inspect(pid));
    }
    let mut rows = Vec::new();
    while let Some(answer) = tasks.join_next().await {
        rows.push(answer.map_err(|_| BUSY)?.map_err(|_| BUSY)?);
    }
    latest(rows, now())
}

pub(super) async fn query() -> Result<[u8; 32], String> {
    timeout(WAIT, async {
        let first = discover().await?;
        if discover().await? != first {
            return Err(CHANGED.to_owned());
        }
        let (_, (_, key)) = first;
        Ok(key)
    })
    .await
    .map_err(|_| BUSY)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn implicit_vault_needs_one_stable_activation() {
        let a = (1, (4, [1; 32]));
        let b = (2, (6, [2; 32]));
        assert_eq!(latest(vec![b, a, (3, (0, [0; 32]))], 7), Ok(b));
        assert!(latest(vec![a, b], 5).is_err());
        assert!(latest(vec![a, (2, (4, [2; 32]))], 5).is_err());
        assert!(latest(vec![a, (2, (3, [1; 32]))], 5).is_err());
        assert!(latest(vec![(1, (0, [1; 32]))], 5).is_err());
    }
}
