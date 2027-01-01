use super::*;
use crate::sync_server::SyncHistory;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

enum Version {
    Local(RecoveryVersion),
    Sync(i64, u64),
}
impl Version {
    fn time(&self) -> SystemTime {
        match self {
            Self::Local(v) => v.modified(),
            Self::Sync(_, seconds) => UNIX_EPOCH
                .checked_add(Duration::from_secs(*seconds))
                .unwrap_or(UNIX_EPOCH),
        }
    }

    fn text(
        &self,
        local: &NoteHistory,
        server: Option<&SyncHistory>,
        path: &str,
    ) -> Result<String> {
        match self {
            Self::Local(v) => local.read(v),
            Self::Sync(id, _) => {
                let text = server.ok_or("Укажите syncRoot")?.read(*id)?;
                local.validate_sync_text(path, &text)?;
                Ok(text)
            }
        }
    }
}

fn number(raw: &str, len: usize) -> Result<usize> {
    raw.parse::<usize>()
        .ok()
        .filter(|n| (1..=len).contains(n))
        .ok_or_else(|| "Выберите номер версии из списка diff с тем же фильтром".into())
}

pub(super) fn run(
    a: &Args,
    path: &str,
    local: &mut NoteHistory,
    out: &mut Output<'_>,
) -> Result<()> {
    local.validate_archive_path(path)?;
    if NoteHistory::is_structured_path(path)
        && a.has("syncRoot")
        && a.get("filter") != Some("local")
    {
        return Err("Для холстов и баз доступна локальная история. Укажите filter=local".into());
    }
    if a.has("to") && !a.has("from") {
        return Err("Для to требуется from".into());
    }
    let filter = a.get("filter");
    match filter {
        Some("sync") if !a.has("syncRoot") => {
            return Err("Укажите syncRoot для базы CheKak Sync".into());
        }
        Some("local" | "sync") | None => {}
        _ => return Err("Выберите filter=local или filter=sync".into()),
    }
    if a.has("key-stdin") && (!a.has("syncRoot") || filter == Some("local") || !a.has("from")) {
        return Err(
            "Флаг key-stdin предназначен для сравнения с версиями syncRoot через from".into(),
        );
    }
    let mut versions = Vec::new();
    if filter != Some("sync") {
        let list = local.versions(path)?;
        skipped(list.skipped);
        versions.extend(list.entries.into_iter().map(Version::Local));
    }
    let server = if let Some(root) = a.get("syncRoot").filter(|_| filter != Some("local")) {
        let key = a
            .has("key-stdin")
            .then(crate::sync_server::archive_key)
            .transpose()?;
        let server = SyncHistory::open(Path::new(root), path, key)?;
        versions.extend(
            server
                .versions()?
                .into_iter()
                .map(|(id, seconds)| Version::Sync(id, seconds)),
        );
        versions.sort_by_key(|v| std::cmp::Reverse(v.time()));
        Some(server)
    } else {
        None
    };
    if let Some(from) = a.get("from") {
        let from = number(from, versions.len())?;
        let to = a.get("to").map(|s| number(s, versions.len())).transpose()?;
        let left = versions[from - 1].text(local, server.as_ref(), path)?;
        let right = match to {
            Some(n) => versions[n - 1].text(local, server.as_ref(), path)?,
            None => local.current(path)?,
        };
        drop(server);
        return diff(out, path, from, to, &left, &right);
    }
    let encrypted = server.as_ref().is_some_and(SyncHistory::encrypted);
    drop(server);
    for (i, v) in versions.iter().enumerate() {
        let n = i + 1;
        let seconds = v
            .time()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|t| t.as_secs());
        let (source, kind, id) = match v {
            Version::Local(item) => ("local", item.kind(), None),
            Version::Sync(id, _) => ("sync", "file", Some(*id)),
        };
        out.row(&format!("{n}\t{source}\t{kind}\t{}\t{}",seconds.unwrap_or_default(),id.map(|v|v.to_string()).unwrap_or_default()),
            || json!({"path":path,"version":n,"source":source,"kind":kind,"unixSeconds":seconds,"syncVersion":id,"encrypted":id.is_some() && encrypted,
                "interrupted":matches!(v, Version::Local(item) if item.interrupted())}))?;
    }
    out.finish(versions.len())
}
