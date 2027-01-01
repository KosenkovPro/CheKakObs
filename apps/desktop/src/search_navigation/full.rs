use super::*;
use crate::search_panel::MatchPart;
use serde_json::{Value, json};

pub(crate) enum MatchInput {
    Panel(Entity<InputState>),
    Block(crate::query_blocks::MatchKey),
}
impl From<Entity<InputState>> for MatchInput {
    fn from(input: Entity<InputState>) -> Self {
        Self::Panel(input)
    }
}
impl From<crate::query_blocks::MatchKey> for MatchInput {
    fn from(key: crate::query_blocks::MatchKey) -> Self {
        Self::Block(key)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    Panel(EntityId),
    Block(crate::query_blocks::MatchKey),
}

struct Snapshot {
    path: String,
    hit: vault::SearchHit,
    source: preview::SearchSource,
    input: MatchInput,
    query: Option<SharedString>,
    epoch: std::sync::Weak<()>,
    vault: Arc<Vault>,
    target: Option<Buffer>,
}

impl Snapshot {
    fn start<T: Send + 'static>(
        d: &Desk,
        path: String,
        hit: vault::SearchHit,
        source: preview::SearchSource,
        input: impl Into<MatchInput>,
        cx: &App,
        consume: impl FnOnce(&Vault, &str, &vault::SearchHit) -> Option<T> + Send + 'static,
    ) -> (Self, Task<Option<T>>) {
        let input = input.into();
        let query = match &input {
            MatchInput::Panel(field) => Some(field.read(cx).value()),
            MatchInput::Block(_) => None,
        };
        let epoch = Arc::downgrade(&d.window_search_epoch);
        let vault = d.v.clone();
        let target = d
            .tabs
            .iter()
            .chain(d.linked_sources.values())
            .find(|t| t.n.path == path)
            .map(|t| Buffer::capture(t, cx));
        let check_path = path.clone();
        let check_hit = hit.clone();
        let check_vault = vault.clone();
        let buffer = target.clone();
        let task = cx.background_executor().spawn(async move {
            if let Some(b) = buffer {
                check_hit.selection_in(&b.text.to_string())?;
                if check_vault.changed(&check_path, &b.revision) {
                    return None;
                }
            }
            consume(&check_vault, &check_path, &check_hit)
        });

        (
            Self {
                path,
                hit,
                source,
                input,
                query,
                epoch,
                vault,
                target,
            },
            task,
        )
    }

    fn current(&self, d: &Desk, cx: &App) -> bool {
        let current = d
            .tabs
            .iter()
            .chain(d.linked_sources.values())
            .find(|t| t.n.path == self.path);
        let buffer_ok = match (&self.target, current) {
            (None, None) => true,
            (Some(snapshot), Some(t)) => {
                snapshot.current(t, cx) && t.conflict.is_none() && !t.e.read(cx).is_composing()
            }
            _ => false,
        };
        buffer_ok
            && Arc::ptr_eq(&self.vault, &d.v)
            && self.epoch.ptr_eq(&Arc::downgrade(&d.window_search_epoch))
            && self.source.current(d, cx)
            && !d.mcp_dialog_open()
            && match &self.input {
                MatchInput::Block(key) => key.current(d, &self.path, &self.hit, cx),
                MatchInput::Panel(input) => {
                    !input.read(cx).is_composing()
                        && Some(input.read(cx).value()) == self.query
                        && (input.entity_id() != d.q.entity_id()
                            || (!d.search_closed(&self.path)
                                && d.results
                                    .as_ref()
                                    .or(d.partial_results.as_ref())
                                    .is_some_and(|r| {
                                        r.groups.iter().any(|g| {
                                            g.path == self.path && g.lines.contains(&self.hit)
                                        })
                                    })))
                }
            }
    }
}

impl MatchPart {
    fn uses_link_format(self) -> bool {
        matches!(
            self,
            Self::Block | Self::BlockEmbed | Self::Section | Self::Embed
        )
    }

    fn fragment(
        self,
        v: &Vault,
        path: &str,
        hit: &vault::SearchHit,
        markdown: bool,
    ) -> Option<vault::Result<String>> {
        let checked = match self {
            Self::Text | Self::Paragraph => return None,
            Self::SectionUri
            | Self::BlockUri
            | Self::ObsidianSectionUri
            | Self::ObsidianBlockUri => v.checked_match_uri_for(
                path,
                hit,
                matches!(self, Self::BlockUri | Self::ObsidianBlockUri),
                matches!(self, Self::ObsidianSectionUri | Self::ObsidianBlockUri),
            ),
            Self::Block | Self::BlockEmbed => v.checked_block_link(path, hit, markdown),
            Self::Section | Self::Embed => v.checked_section_link(path, hit, markdown),
        };
        checked.map(|result| {
            result.map(|link| {
                if matches!(self, Self::Embed | Self::BlockEmbed) {
                    format!("!{link}")
                } else {
                    link
                }
            })
        })
    }
}

pub(crate) struct MatchRead {
    backlink_section: Option<&'static str>,
    markdown: Option<bool>,
    snapshot: Snapshot,
    task: Task<Option<chekakobs_mcp::Reply>>,
}

impl MatchRead {
    pub(crate) fn start(
        d: &Desk,
        path: String,
        hit: vault::SearchHit,
        source: preview::SearchSource,
        input: impl Into<MatchInput>,
        args: &Value,
        cx: &App,
    ) -> Self {
        let args = args.clone();
        let line = hit.row + 1;
        let part = args["section"].as_str().and_then(MatchPart::parse);
        let markdown = d.workspace.links.markdown;
        let (snapshot, task) =
            Snapshot::start(d, path, hit, source, input, cx, move |v, path, hit| {
                let part = part?;
                if part == MatchPart::Paragraph {
                    return v.with_checked_paragraph(path, hit, |text| {
                        let mut page = Self::text_page(text, &args, Some(line))?;
                        page["section"] = json!(part.id());
                        Ok(page)
                    });
                }
                if part == MatchPart::Text {
                    return v.with_checked_match(path, hit, |text| {
                        Self::text_page(text, &args, Some(line))
                    });
                }
                part.fragment(v, path, hit, markdown).map(|result| {
                    let link = result
                        .map_err(|_| "No unambiguous heading or marked block covers this match")?;
                    let mut page = Self::text_page(&link, &args, Some(line))?;
                    page["section"] = json!(part.id());
                    if part.uses_link_format() {
                        page["markdown"] = json!(markdown);
                    }
                    Ok(page)
                })
            });
        Self {
            backlink_section: None,
            snapshot,
            task,
            markdown: part
                .is_some_and(MatchPart::uses_link_format)
                .then_some(markdown),
        }
    }

    pub(crate) fn for_backlinks(mut self, section: &'static str) -> Self {
        self.backlink_section = Some(section);
        self
    }

    pub(crate) async fn finish(
        self,
        desk: &WeakEntity<Desk>,
        cx: &mut gpui::AsyncWindowContext,
    ) -> chekakobs_mcp::Reply {
        let stale = "Search or document changed. Refresh the search results";
        let page = self.task.await.ok_or(stale)?;
        if !desk
            .read_with(cx, |d, cx| {
                self.markdown
                    .is_none_or(|m| m == d.workspace.links.markdown)
                    && self.snapshot.current(d, cx)
            })
            .unwrap_or(false)
        {
            return Err(stale);
        }
        let mut page = page?;
        if let Some(section) = self.backlink_section {
            page["part"] = page["section"].take();
            page["section"] = json!(section);
        }
        Ok(page)
    }

    pub(crate) fn byte_page(text: &str, args: &Value) -> chekakobs_mcp::Reply {
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let tail = text
            .get(offset..)
            .ok_or("Expected a UTF-8 byte boundary in the text")?;
        Self::page_from_chars(tail.chars(), offset, text.len(), args)
    }

    pub(crate) fn page_from_chars(
        tail: impl Iterator<Item = char>,
        offset: usize,
        total: usize,
        args: &Value,
    ) -> chekakobs_mcp::Reply {
        let max = args["chunkBytes"].as_u64().unwrap_or(8192) as usize;
        if !(4..=49152).contains(&max) || offset > total {
            return Err("Check byte offset and chunkBytes");
        }
        // Reserve space for JSON escapes, metadata and the MCP response envelope.
        let mut budget = 49152;
        let mut text = String::with_capacity(max.min(total - offset));
        for c in tail {
            let cost = match c {
                '"' | '\\' => 2,
                '\0'..='\u{1f}' => 6,
                _ => c.len_utf8(),
            };
            if text.len() + c.len_utf8() > max || cost > budget {
                break;
            }
            budget -= cost;
            text.push(c);
        }
        let end = offset + text.len();
        Ok(json!({"state":"ready","token":args["token"],"text":text,
            "offset":offset,"totalBytes":total,"nextOffset":(end<total).then_some(end)}))
    }

    pub(crate) fn text_page(text: &str, args: &Value, line: Option<u32>) -> chekakobs_mcp::Reply {
        let mut page = Self::byte_page(text, args)?;
        if let Some(line) = line {
            page["section"] = json!("fullMatch");
            page["hit"] = args["hit"].clone();
            page["line"] = json!(line);
        } else {
            page["section"] = json!("queryText");
            page["row"] = args["row"].clone();
        }
        Ok(page)
    }
}

pub(crate) struct MatchCopy {
    input: Owner,
    serial: u64,
    state: &'static str,
    part: MatchPart,
    error: Option<String>,
}

impl MatchCopy {
    pub(crate) fn record(&self, input: EntityId) -> Option<serde_json::Value> {
        self.for_owner(Owner::Panel(input))
    }
    pub(crate) fn block_record(&self, key: crate::query_blocks::MatchKey) -> Option<Value> {
        self.for_owner(Owner::Block(key))
    }
    fn for_owner(&self, input: Owner) -> Option<Value> {
        (self.input == input)
            .then(|| serde_json::json!({"id":self.serial.to_string(),"state":self.state,"part":self.part.id(),"error":self.error}))
    }
}

impl Desk {
    pub(crate) fn copy_search_match(
        &mut self,
        path: String,
        hit: vault::SearchHit,
        source: preview::SearchSource,
        input: impl Into<MatchInput>,
        part: MatchPart,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let input = input.into();
        let input_id = match &input {
            MatchInput::Panel(field) if !field.read(cx).is_composing() => {
                Owner::Panel(field.entity_id())
            }
            MatchInput::Block(key) if key.current(self, &path, &hit, cx) => Owner::Block(*key),
            _ => return Err("Search input or embedded query changed"),
        };
        if hit.match_bytes() == 0 || !source.current(self, cx) {
            return Err("Choose a nonempty match in the current search");
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let started = std::time::Instant::now();
        let markdown = self.workspace.links.markdown;
        let (snapshot, task) = Snapshot::start(
            self,
            path,
            hit,
            source,
            input,
            cx,
            move |v, path, hit| match part {
                MatchPart::Paragraph => {
                    v.with_checked_paragraph(path, hit, |text| Ok(text.to_owned()))
                }
                MatchPart::Text => v.with_checked_match(path, hit, |text| Ok(text.to_owned())),
                _ => part.fragment(v, path, hit, markdown),
            },
        );
        self.search_panel.match_copy = Some(MatchCopy {
            input: input_id,
            serial,
            state: "pending",
            part,
            error: None,
        });
        cx.spawn(async move |this, cx| {
            let text = task.await;
            let _ = this.update(cx, |d, cx| {
                if !d
                    .search_panel
                    .match_copy
                    .as_ref()
                    .is_some_and(|job| job.serial == serial)
                {
                    return;
                }
                let valid = started.elapsed() < std::time::Duration::from_secs(5)
                    && snapshot.current(d, cx);
                let lang = d.appearance.language;
                let valid =
                    valid && (!part.uses_link_format() || markdown == d.workspace.links.markdown);
                let state = match text.filter(|_| valid) {
                    Some(Ok(value)) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(value));
                        d.status = match part {
                            MatchPart::Paragraph => {
                                lang.text("Абзац скопирован", "Paragraph copied")
                            }
                            MatchPart::Text => {
                                lang.text("Совпадение скопировано целиком", "Full match copied")
                            }
                            MatchPart::Section => {
                                lang.text("Ссылка на раздел скопирована", "Section link copied")
                            }
                            MatchPart::Embed => {
                                lang.text("Встраивание раздела скопировано", "Section embed copied")
                            }
                            MatchPart::Block => {
                                lang.text("Ссылка на блок скопирована", "Block link copied")
                            }
                            MatchPart::SectionUri | MatchPart::ObsidianSectionUri => {
                                lang.text("URI раздела скопирован", "Section URI copied")
                            }
                            MatchPart::BlockUri | MatchPart::ObsidianBlockUri => {
                                lang.text("URI блока скопирован", "Block URI copied")
                            }
                            MatchPart::BlockEmbed => {
                                lang.text("Встраивание блока скопировано", "Block embed copied")
                            }
                        }
                        .into();
                        "copied"
                    }
                    Some(Err(message)) => {
                        d.status = message;
                        "unavailable"
                    }
                    None => {
                        d.status = lang
                            .text(
                                "Не удалось скопировать совпадение. Обновите поиск",
                                "Could not copy match. Refresh search",
                            )
                            .into();
                        "stale"
                    }
                };
                d.search_panel.match_copy = Some(MatchCopy {
                    input: input_id,
                    serial,
                    state,
                    part,
                    error: (state != "copied").then(|| d.status.clone()),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        Ok(serde_json::json!({"state":"pending","id":serial.to_string(),"part":part.id()}))
    }
}

#[cfg(test)]
mod match_pages {
    use super::*;

    #[test]
    fn read_match_preserves_utf8_boundaries_and_limits_json_escapes() {
        let text = "Я🦀中\n";
        let mut args = json!({"token":"report","chunkBytes":4});
        let mut joined = String::new();
        for (start, end) in [(0, Some(2)), (2, Some(6)), (6, None)] {
            args["offset"] = json!(start);
            let page = MatchRead::byte_page(text, &args).unwrap();
            assert_eq!(page["nextOffset"], json!(end));
            assert_eq!(page["totalBytes"], text.len());
            assert_eq!(page["token"], "report");
            joined.push_str(page["text"].as_str().unwrap());
        }
        assert_eq!(joined, text);
        for bad in [1, 3, 7, 11] {
            args["offset"] = json!(bad);
            assert!(MatchRead::byte_page(text, &args).is_err());
        }
        let controls = "\u{1f}".repeat(9000);
        let first = MatchRead::byte_page(&controls, &json!({"chunkBytes":49152})).unwrap();
        assert_eq!(first["nextOffset"], 8192);
        assert!(first.to_string().len() < 65536);
    }
}
