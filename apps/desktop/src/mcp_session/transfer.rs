//! One bounded, in-memory transfer per stdio session. No clipboard or file access.
use super::{Arc, Duration, Instant, Reply, Value, digest_hex, json};

const TTL: Duration = Duration::from_secs(15 * 60);
const MAX_PARTS: usize = 4096;
const TSV_LIMIT: usize = 4 * 1024 * 1024;
const CSS_LIMIT: usize = 512 * 1024;
const LIMIT: usize = chekakobs_drop::LIMIT;

#[derive(Default)]
struct Stream {
    content: String,
    next: usize,
    digest: Option<String>,
}

impl Stream {
    fn append(&mut self, args: &Value, limit: usize) -> Result<(), &'static str> {
        if self.digest.is_some() || args["part"].as_u64() != Some(self.next as u64) {
            return Err("Part out of order or field complete. Read desktop_transfer status.");
        }
        let chunk = args["chunk"]
            .as_str()
            .filter(|s| !s.is_empty() && !s.contains('\0'))
            .ok_or("Supply a nonempty chunk without NUL")?;
        let last = args["last"]
            .as_bool()
            .ok_or("Specify last for this field")?;
        let size = self.content.len().saturating_add(chunk.len());
        if size > limit || (!last && size == limit) {
            return Err(if limit == TSV_LIMIT {
                "Bases TSV must fit in 4 MiB UTF-8 including the final part"
            } else if limit == CSS_LIMIT {
                "CSS must fit in 512 KiB UTF-8 including the final part"
            } else {
                "Each field must fit in 1 MiB UTF-8 including the final part"
            });
        }
        if self.next >= MAX_PARTS || (!last && self.next + 1 == MAX_PARTS) {
            return Err("At most 4096 parts per field");
        }
        self.content.push_str(chunk);
        self.next += 1;
        if last {
            self.digest = Some(digest_hex(&self.content));
        }
        Ok(())
    }

    fn status(&self) -> Value {
        json!({"bytes":self.content.len(),"parts":self.next,
            "nextPart":self.digest.is_none().then_some(self.next),"sha256":self.digest})
    }
}

struct Pending {
    id: String,
    owner: Arc<()>,
    updated: Instant,
    text: Option<Stream>,
    html: Option<Stream>,
    css: Option<Stream>,
    tsv: Option<Stream>,
}

impl Pending {
    fn token(&self) -> Option<String> {
        let digest = |field: &Option<Stream>| match field {
            Some(s) => s.digest.clone(),
            None => Some(String::new()),
        };
        Some(digest_hex(&format!(
            "{}:{}:{}:{}:{}",
            self.id,
            digest(&self.text)?,
            digest(&self.html)?,
            digest(&self.css)?,
            digest(&self.tsv)?
        )))
    }

    fn status(&self) -> Value {
        let token = self.token();
        json!({"state":if token.is_some() {"ready"} else {"receiving"},
            "transfer":self.id,"transferToken":token,
            "text":self.text.as_ref().map(Stream::status),"html":self.html.as_ref().map(Stream::status),
            "css":self.css.as_ref().map(Stream::status),"tsv":self.tsv.as_ref().map(Stream::status),
            "expiresInSeconds":TTL.saturating_sub(self.updated.elapsed()).as_secs()})
    }
}

#[derive(Default)]
pub(super) struct Store {
    pending: Option<Pending>,
    serial: u64,
}

impl Store {
    /// Release the buffers even if a client disconnects mid-upload or leaves
    /// the editor running without sending another request.
    pub(super) async fn receive<T>(
        &mut self,
        requests: &async_channel::Receiver<T>,
        executor: &gpui::BackgroundExecutor,
    ) -> Result<T, async_channel::RecvError> {
        use std::{future::poll_fn, pin::pin, task::Poll};
        if let Some(pending) = &self.pending {
            let duration = TTL.saturating_sub(pending.updated.elapsed());
            let mut deadline = pin!(executor.timer(duration));
            let mut request = pin!(requests.recv());
            let received = poll_fn(|cx| {
                if deadline.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(None);
                }
                request.as_mut().poll(cx).map(Some)
            })
            .await;
            if let Some(received) = received {
                return received;
            }
            self.pending = None;
        }
        requests.recv().await
    }

    pub(super) fn expire(&mut self, owner: &Arc<()>) {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| !Arc::ptr_eq(&p.owner, owner) || p.updated.elapsed() >= TTL)
        {
            self.pending = None;
        }
    }

    pub(super) fn stage_typed(&mut self, text: String, args: &Value, owner: &Arc<()>) -> Reply {
        self.expire(owner);
        if text.is_empty() || text.len() > TSV_LIMIT {
            return Err("Expected a typed selection up to 4 MiB");
        }
        let hash = digest_hex(&text);
        if args.get("typedToken").is_some() && args["typedToken"] != hash {
            return Err("Selection changed. Read the typed selection again");
        }
        self.handle(&json!({"operation":"begin","format":"tsv"}), owner)?;
        let pending = self.pending.as_mut().ok_or("Missing transfer")?;
        pending.tsv = Some(Stream {
            content: text,
            next: 1,
            digest: Some(hash),
        });
        Ok(pending.status())
    }

    pub(super) fn handle(&mut self, args: &Value, owner: &Arc<()>) -> Reply {
        let op = args["operation"].as_str().ok_or("Missing operation")?;
        let keys: &[&str] = match op {
            "begin" => &["format"],
            "status" => &["transfer"],
            "discard" => &["transfer"],
            "append" => &["transfer", "field", "part", "chunk", "last"],
            _ => return Err("Unknown transfer operation"),
        };
        if !args.as_object().is_some_and(|m| {
            m.keys()
                .all(|k| k == "operation" || keys.contains(&k.as_str()))
        }) {
            return Err("Unexpected field for this transfer operation");
        }
        if op == "begin" {
            if self.pending.is_some() {
                return Err(
                    "A transfer exists. Read status or discard it before starting another.",
                );
            }
            let format = args["format"]
                .as_str()
                .filter(|f| matches!(*f, "text" | "html" | "both" | "css" | "tsv"))
                .ok_or("Choose format text, html, both, css or tsv")?;
            self.serial = self.serial.wrapping_add(1);
            let updated = Instant::now();
            let pending = Pending {
                id: digest_hex(&format!(
                    "transfer/{:p}/{updated:?}/{}",
                    Arc::as_ptr(owner),
                    self.serial
                )),
                owner: owner.clone(),
                updated,
                text: matches!(format, "text" | "both").then(Stream::default),
                html: matches!(format, "html" | "both").then(Stream::default),
                css: (format == "css").then(Stream::default),
                tsv: (format == "tsv").then(Stream::default),
            };
            let status = pending.status();
            self.pending = Some(pending);
            return Ok(status);
        }
        if op == "status" && args.get("transfer").is_none() {
            return Ok(self
                .pending
                .as_ref()
                .map_or_else(|| json!({"state":"empty"}), Pending::status));
        }
        let pending = self
            .pending
            .as_mut()
            .filter(|p| args["transfer"] == p.id)
            .ok_or("Unknown or expired transfer. Read status.")?;
        match op {
            "discard" => {
                self.pending = None;
                return Ok(json!({"state":"discarded"}));
            }
            "append" => {
                let stream = match args["field"].as_str() {
                    Some("text") => pending.text.as_mut(),
                    Some("html") => pending.html.as_mut(),
                    Some("css") => pending.css.as_mut(),
                    Some("tsv") => pending.tsv.as_mut(),
                    _ => None,
                }
                .ok_or("Field not selected at begin")?;
                stream.append(
                    args,
                    if args["field"] == "tsv" {
                        TSV_LIMIT
                    } else if args["field"] == "css" {
                        CSS_LIMIT
                    } else {
                        LIMIT
                    },
                )?;
                pending.updated = Instant::now();
            }
            _ => {}
        }
        Ok(pending.status())
    }

    fn ready(&self, args: &Value) -> Result<&Pending, &'static str> {
        let pending = self.pending.as_ref().ok_or("No pending transfer")?;
        let token = pending
            .token()
            .ok_or("Finish every field before applying the transfer")?;
        if args["transferToken"] != token {
            return Err("Stale transferToken");
        }
        Ok(pending)
    }

    pub(super) fn css_source(&self, args: &Value) -> Result<&str, &'static str> {
        let mode = if args["operation"] == "openReview" && args["kind"] == "css" {
            &args["cssMode"]
        } else {
            &args["operation"]
        };
        if args.get("source").is_some()
            || args.get("fromClipboard").is_some()
            || !(matches!(mode.as_str(), Some("merge" | "replace"))
                || args["operation"] == "themeInstall"
                || (mode == "snippets" && args.get("snippetNames").is_some()))
        {
            return Err(
                "Use a CSS transfer only for merge, replace, themeInstall or a named snippet without inline source",
            );
        }
        let pending = self.ready(args)?;
        pending
            .css
            .as_ref()
            .map(|s| s.content.as_str())
            .ok_or("Begin with format css")
    }

    /// The caller validates the fresh editor/view token independently.
    /// Only expand explicitly supported text fields after schema validation.
    pub(super) fn expand(&self, name: &str, args: &Value) -> Reply {
        let pending = self.ready(args)?;
        if pending.css.is_some() {
            return Err("CSS transfers are only for theme preview and import");
        }
        if ["text", "html", "tsv"]
            .iter()
            .any(|key| args.get(key).is_some())
        {
            return Err("Do not combine inline data with transferToken");
        }
        let mut result = args.clone();
        result.as_object_mut().unwrap().remove("transferToken");
        if name == "desktop_range_plan" {
            let stream = pending
                .tsv
                .as_ref()
                .ok_or("Begin with format tsv for Bases")?;
            if args.get("mode").is_some()
                && !matches!(
                    args["mode"].as_str(),
                    Some(
                        "values" | "typedValues" | "repeatValues" | "appendLists" | "replaceLists"
                    )
                )
            {
                return Err("This range mode does not accept TSV");
            }
            result["tsv"] = json!(stream.content);
            return Ok(result);
        }
        if pending.tsv.is_some() {
            return Err("TSV transfers are only for desktop_range_plan");
        }
        let text = pending.text.as_ref();
        let html = pending.html.as_ref();
        let single = match (name, args["id"].as_str(), args["operation"].as_str()) {
            ("desktop_drop_text", _, _) => {
                if let Some(t) = text {
                    result["text"] = json!(t.content);
                }
                if let Some(h) = html {
                    result["html"] = json!(h.content);
                }
                return Ok(result);
            }
            ("desktop_editor_command", Some("paste-html"), _) if text.is_none() => {
                html.map(|s| ("text", s))
            }
            ("desktop_editor_command", Some("paste-plain" | "paste-lines"), _)
                if html.is_none() =>
            {
                text.map(|s| ("text", s))
            }
            ("desktop_table_control", _, Some("pasteHtml")) if text.is_none() => {
                html.map(|s| ("html", s))
            }
            ("desktop_table_control", _, Some("pasteText")) if html.is_none() => {
                text.map(|s| ("text", s))
            }
            ("desktop_table_control", _, Some("paste")) if html.is_none() => {
                text.map(|s| ("tsv", s))
            }
            ("desktop_insert_table", _, _)
                if html.is_none()
                    && ["rows", "columns", "cancel"]
                        .iter()
                        .all(|k| args.get(k).is_none()) =>
            {
                text.map(|s| ("tsv", s))
            }
            _ => None,
        };
        let (key, stream) =
            single.ok_or("Transfer format does not match the requested paste action")?;
        result[key] = json!(stream.content);
        Ok(result)
    }

    pub(super) fn consume(&mut self, reply: &Reply) {
        if let Ok(value) = reply
            && (value["applied"] == true
                || value["dispatched"] == true
                || matches!(value["state"].as_str(), Some("edited" | "unchanged")))
        {
            self.pending = None;
        }
    }
}
