use crate::{Desk, Tab, mcp_session};
use gpui::App;
use gpui_component::input::Rope;
use ropey::{LineType, extra::esoterica::ropes_are_instances};
use serde_json::{Value, json};
use std::cell::{OnceCell, RefCell};

// Immutable rope clones share storage. Never hash the entire note on each
// frame or retain IME preedit content in a status snapshot.
#[derive(Default)]
pub(crate) struct BufferCache(RefCell<Option<Buffer>>);
struct Buffer {
    source: Rope,
    base: String,
    dirty: bool,
    revision: OnceCell<Option<String>>,
}

struct State {
    phase: &'static str,
    dirty: bool,
    current_draft: bool,
    pending: Option<(bool, bool)>,
    revision: Option<String>,
}

impl Tab {
    fn committed_buffer(&self, text: &Rope) -> std::cell::Ref<'_, Buffer> {
        let mut cache = self.save_cache.0.borrow_mut();
        if cache
            .as_ref()
            .is_none_or(|b| b.base != self.n.rev || !ropes_are_instances(&b.source, text))
        {
            *cache = Some(Buffer {
                source: text.clone(),
                base: self.n.rev.clone(),
                dirty: text != self.n.text.as_str(),
                revision: OnceCell::new(),
            });
        }
        drop(cache);
        std::cell::Ref::map(self.save_cache.0.borrow(), |slot| slot.as_ref().unwrap())
    }

    pub(crate) fn committed_dirty(&self, cx: &App) -> bool {
        self.committed_buffer(self.e.read(cx).committed_text())
            .dirty
    }
}

impl Desk {
    fn save_state(&self, t: &Tab, details: bool, cx: &App) -> State {
        let editor = t.e.read(cx);
        let text = editor.committed_text();
        let b = t.committed_buffer(text);
        let revision = || {
            b.revision
                .get_or_init(|| {
                    if !b.dirty {
                        Some(t.n.rev.clone())
                    } else {
                        self.v.buffer_revision(&t.n, &text.to_string()).ok()
                    }
                })
                .as_deref()
        };
        let current_draft = t.draft.as_ref().is_some_and(|d| {
            d.matches_size(
                &t.n,
                text.len(),
                text.byte_to_line_idx(text.len(), LineType::LF),
            ) && revision() == Some(d.revision())
        });
        let pending = self
            .pending_save
            .as_ref()
            .and_then(|job| {
                job.snapshots
                    .iter()
                    .find(|(id, _, _)| *id == t.e.entity_id())
            })
            .map(|(_, snapshot, full)| {
                (
                    *full,
                    ropes_are_instances(snapshot, text) || snapshot == text,
                )
            });
        let phase = if t.conflict.is_some() {
            "conflict"
        } else if let Some((full, current)) = pending {
            if !current {
                "pendingOlder"
            } else if full {
                "saving"
            } else {
                "checkpointing"
            }
        } else if t.opening {
            "opening"
        } else if !b.dirty {
            "clean"
        } else if current_draft {
            "draft"
        } else {
            "modified"
        };
        State {
            phase,
            dirty: b.dirty,
            current_draft,
            pending,
            revision: if details {
                revision().map(str::to_owned)
            } else {
                None
            },
        }
    }

    pub(crate) fn buffer_dirty(&self, t: &Tab, cx: &App) -> bool {
        t.committed_dirty(cx)
    }

    pub(crate) fn save_phase(&self, t: &Tab, cx: &App) -> &'static str {
        if t.e.read(cx).is_composing() && t.conflict.is_none() {
            return "composing";
        }
        self.save_state(t, false, cx).phase
    }

    pub(crate) fn save_label(&self, t: &Tab, cx: &App) -> Option<&'static str> {
        self.phase_label(self.save_phase(t, cx))
    }

    pub(crate) fn phase_label(&self, phase: &str) -> Option<&'static str> {
        let lang = self.appearance.language;
        Some(match phase {
            "composing" => lang.text("Ввод…", "Composing…"),
            "conflict" => lang.text("Конфликт", "Conflict"),
            "pendingOlder" => lang.text("Есть новые правки", "Newer edits"),
            "saving" => lang.text("Сохранение…", "Saving…"),
            "checkpointing" => lang.text("Запись черновика…", "Saving draft…"),
            "opening" => lang.text("Открытие…", "Opening…"),
            "draft" => lang.text("Черновик", "Draft"),
            "modified" => lang.text("Изменено", "Modified"),
            _ => return None,
        })
    }

    pub(crate) fn save_tooltip(&self, t: &Tab, cx: &App) -> String {
        match self.save_label(t, cx) {
            Some(label) => format!("{} · {label}", t.n.path),
            None => t.n.path.clone(),
        }
    }

    pub(crate) fn save_snapshot(&self, t: &Tab, cx: &App) -> Value {
        let state = self.save_state(t, true, cx);
        json!({"phase":state.phase,"dirty":state.dirty,"baseRevision":t.n.rev,
            "bufferRevision":state.revision,"composing":t.e.read(cx).is_composing(),
            "draftRevision":t.draft.as_ref().map(|d| d.revision()),"draftCurrent":state.current_draft,
            "pendingTarget":state.pending.map(|(full,_)|if full{"note"}else{"draft"}),
            "pendingCurrent":state.pending.map(|(_,current)|current)})
    }

    // A linked preview can outlive its editor and report a failed disk refresh.
    // Keep these snapshots out of the writable tab list. Hash map iteration
    // order must not affect pagination or conflict review tokens.
    pub(crate) fn save_owners(&self) -> impl Iterator<Item = (&Tab, bool)> {
        let mut parked = self.linked_sources.values().collect::<Vec<_>>();
        parked.sort_unstable_by(|a, b| {
            a.n.path
                .cmp(&b.n.path)
                .then_with(|| a.e.entity_id().cmp(&b.e.entity_id()))
        });
        self.tabs
            .iter()
            .map(|t| (t, false))
            .chain(parked.into_iter().map(|t| (t, true)))
    }

    pub(crate) fn mcp_save_states(&self, a: &Value, cx: &App) -> chekakobs_mcp::Reply {
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let rows: Vec<_>=self.save_owners().map(|(t, closed)|json!({
            "sourceClosed":closed,"externalPending":self.sweep.pending.contains(&t.e.entity_id()),
            "path":t.n.path,"owner":format!("{:?}",t.e.entity_id()),"detached":t.popout.is_some(),
            "conflict":t.conflict,"save":self.save_snapshot(t,cx)
        })).collect();
        let total = rows.len();
        if offset > total {
            return Err("Invalid save state offset");
        }
        let token = mcp_session::digest_hex(
            &json!([
                format!("{:p}", std::sync::Arc::as_ptr(&self.vault_session)),
                rows
            ])
            .to_string(),
        );
        if (offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err("Editor states changed. Refresh desktop_save_states");
        }
        if a.get("verifyDisk").is_some()
            && (a.get("verifyOwner").is_none() || !a["verifyDisk"].is_boolean())
        {
            return Err("Supply verifyDisk as a boolean with verifyOwner and token");
        }
        if let Some(owner) = a.get("verifyOwner") {
            if a["token"] != token
                || a.get("offset").is_some()
                || a.get("itemOffset").is_some()
                || a.get("limit").is_some()
            {
                return Err(
                    "Supply verifyOwner and a fresh desktop_save_states token without pagination",
                );
            }
            let (t, _) = self
                .save_owners()
                .find(|(t, _)| owner == &format!("{:?}", t.e.entity_id()))
                .ok_or("Unknown save owner")?;
            let state = self.save_snapshot(t, cx);
            let result = if self
                .pending_save
                .as_ref()
                .is_some_and(|job| job.contains(t.e.entity_id()))
            {
                "pending"
            } else if let Some(draft) = &t.draft {
                match self.v.verify_draft(&t.n.path, draft) {
                    Ok(true) if state["draftCurrent"] == true => "current",
                    Ok(true) => "otherRevision",
                    Ok(false) => "missingOrChanged",
                    Err(_) => "unavailable",
                }
            } else {
                "noDraft"
            };
            let mut verification =
                json!({"owner":owner,"path":t.n.path,"result":result,"save":state});
            if a["verifyDisk"] == true {
                verification["disk"] = if result == "pending" || t.opening {
                    json!({"status":"pending"})
                } else if !self.v.contains_note(&t.n.path) {
                    json!({"status":"notIndexed","confirmedMissing":self.v.note_absent(&t.n.path)})
                } else {
                    // Match the conflict review reader. Windows pins the file
                    // against concurrent writes for the whole revision digest.
                    match self.v.review_revision(&t.n.path) {
                        Ok(revision) => json!({
                            "status":if revision == t.n.rev { "current" } else { "changed" },
                            "revision":revision,
                            "matchesBuffer":state["bufferRevision"].as_str().map(|r| r == revision),
                        }),
                        Err(_) => {
                            json!({"status":"unavailable","confirmedMissing":self.v.note_absent(&t.n.path)})
                        }
                    }
                };
            }
            return Ok(json!({"verification":verification,"token":token}));
        }
        let (items, next) =
            mcp_session::record_page(a, offset, total, rows.into_iter().skip(offset).take(limit))?;
        Ok(json!({"items":items,"total":total,"nextOffset":next,"token":token}))
    }
}
