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

impl Desk {
    fn save_state(&self, t: &Tab, details: bool, cx: &App) -> State {
        let editor = t.e.read(cx);
        let text = editor.committed_text();
        let mut cache = t.save_cache.0.borrow_mut();
        if cache
            .as_ref()
            .is_none_or(|b| b.base != t.n.rev || !ropes_are_instances(&b.source, text))
        {
            *cache = Some(Buffer {
                source: text.clone(),
                base: t.n.rev.clone(),
                dirty: text != t.n.text.as_str(),
                revision: OnceCell::new(),
            });
        }
        let b = cache.as_ref().unwrap();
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

    pub(crate) fn save_label(&self, t: &Tab, cx: &App) -> Option<&'static str> {
        let lang = self.appearance.language;
        if t.e.read(cx).is_composing() && t.conflict.is_none() {
            return Some(lang.text("Ввод…", "Composing…"));
        }
        Some(match self.save_state(t, false, cx).phase {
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

    pub(crate) fn mcp_save_states(&self, a: &Value, cx: &App) -> chekakobs_mcp::Reply {
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let rows: Vec<_>=self.tabs.iter().map(|t|json!({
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
        let (items, next) =
            mcp_session::record_page(a, offset, total, rows.into_iter().skip(offset).take(limit))?;
        Ok(json!({"items":items,"total":total,"nextOffset":next,"token":token}))
    }
}
