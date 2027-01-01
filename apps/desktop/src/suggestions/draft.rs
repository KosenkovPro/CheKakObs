//! Validate links away from the UI thread. Only the original editor may accept the result.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) type Checks = std::collections::HashMap<Option<WindowId>, Receipt>;

pub(crate) struct Receipt {
    pub id: u64,
    pub path: String,
    pub stamp: Weak<()>,
    pub result: Option<vault::Result<()>>,
}

impl Receipt {
    pub fn json(&self) -> serde_json::Value {
        let state = match self.result {
            None => "checking",
            Some(Ok(())) => "drafted",
            Some(Err(_)) => "error",
        };
        serde_json::json!({"state":state, "id":self.id, "path":self.path,
            "error":self.result.as_ref().and_then(|r| r.as_ref().err())})
    }

    pub fn pending(&self) -> bool {
        self.result.is_none()
    }
}

pub(crate) struct Job {
    window: Option<WindowId>,
    path: String,
    format: vault::LinkFormat,
    stamp: Arc<()>,
    selections: Vec<(std::ops::Range<usize>, bool)>,
    task: Task<vault::Result<vault::FormatEdit>>,
}

impl Panel {
    pub(crate) fn prepare_draft(
        &self,
        desk: &Desk,
        t: &Tab,
        i: usize,
        stamp: &Arc<()>,
        window: Option<WindowId>,
        cx: &mut Context<Desk>,
    ) -> vault::Result<Job> {
        let stale = "Обновите упоминания в черновике";
        if desk.draft_checks.get(&window).is_some_and(Receipt::pending) {
            return Err(desk
                .appearance
                .language
                .text("Идёт проверка ссылки", "Checking link")
                .into());
        }
        if !self.draft
            || !self.valid_buffer(desk, t, cx)
            || self.batch.is_some()
            || desk.jump_busy(cx)
            || desk.mcp_dialog_open()
            || cx.has_active_drag()
            || t.e.read(cx).is_composing()
            || t.picture_paste.pending()
        {
            return Err(stale.into());
        }
        let (_, hit) = self.pick(i, stamp).ok_or(stale)?;
        let format = desk.workspace.links;
        let vault = desk.v.clone();
        let path = self.path.clone();
        let buffer = self.buffer.clone();
        let task = cx.background_executor().spawn(async move {
            let source = vault.read(&path)?;
            vault.draft_mention_edit(&source, &buffer.to_string(), &hit, format)
        });
        Ok(Job {
            window,
            path: self.path.clone(),
            format,
            stamp: stamp.clone(),
            selections: t.e.read(cx).selections(),
            task,
        })
    }
}

impl Desk {
    pub(crate) fn queue_draft(
        &mut self,
        job: Job,
        w: &Window,
        cx: &mut Context<Self>,
        valid: impl FnOnce(&Desk, &Window, &App) -> bool + 'static,
    ) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let Job {
            window,
            path,
            format,
            stamp,
            selections,
            task,
        } = job;
        let owner = w.window_handle();
        let focus = w.focused(cx);
        let active = w.is_window_active();
        self.draft_checks
            .retain(|key, _| key.is_none_or(|k| self.window_mentions.contains_key(&k)));
        self.draft_checks.insert(
            window,
            Receipt {
                id,
                path,
                stamp: Arc::downgrade(&stamp),
                result: None,
            },
        );
        self.status = self
            .appearance
            .language
            .text("Проверка ссылки…", "Checking link…")
            .into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let checked = task.await;
            let delivered = owner.update(cx, |_, w, cx| {
                let _ = this.update(cx, |desk, cx| {
                    if desk.draft_checks.get(&window).is_none_or(|r| r.id != id) {
                        return;
                    }
                    let stale = desk.appearance.language.text(
                        "Вставка отменена. Вернитесь к упоминанию и повторите.",
                        "Insertion cancelled. Return to the mention and retry.",
                    );
                    let applied = (|| -> vault::Result<Entity<EditorState>> {
                        let edit = checked?;
                        if !valid(desk, w, cx)
                            || focus != w.focused(cx)
                            || active != w.is_window_active()
                            || desk.workspace.links != format
                            || desk.jump_busy(cx)
                            || desk.mcp_dialog_open()
                            || cx.has_active_drag()
                        {
                            return Err(stale.into());
                        }
                        let (panel, t) = match window {
                            None => (desk.sidebar.suggestions.as_ref(), desk.outgoing_tab()),
                            Some(key) => (
                                desk.window_mentions
                                    .get(&key)
                                    .and_then(|r| r.suggestions.as_ref()),
                                desk.window_tab(owner),
                            ),
                        };
                        let (panel, t) = panel.zip(t).ok_or(stale)?;
                        if !Arc::ptr_eq(&panel.stamp, &stamp)
                            || !panel.valid_buffer(desk, t, cx)
                            || t.picture_paste.pending()
                            || t.e.read(cx).selections() != selections
                        {
                            return Err(stale.into());
                        }
                        // Validation used the same immutable Rope, including encoding and
                        // table boundaries. Do not copy the full document again on the UI thread.
                        t.e.update(cx, |field, cx| {
                            if !field.can_replace_exact_range(&edit.range) {
                                return Err(stale.to_owned());
                            }
                            field.focus(w, cx);
                            field
                                .replace_exact_selection_edit(
                                    edit.range,
                                    edit.text,
                                    edit.selections,
                                    w,
                                    cx,
                                )
                                .then_some(())
                                .ok_or_else(|| stale.to_owned())
                        })?;
                        Ok(t.e.clone())
                    })();
                    if let Some(receipt) = desk.draft_checks.get_mut(&window) {
                        receipt.result = Some(applied.as_ref().map(|_| ()).map_err(Clone::clone));
                    }
                    if let Some(rail) = window.and_then(|k| desk.window_mentions.get_mut(&k)) {
                        rail.error = applied.as_ref().err().cloned();
                        if applied.is_ok() {
                            rail.suggestions = None;
                        }
                    }
                    match applied {
                        Ok(editor) => {
                            if window.is_none() {
                                desk.sidebar.suggestions = None;
                            }
                            desk.finish_draft_link(editor, cx);
                        }
                        Err(message) => {
                            desk.status = message;
                            cx.notify();
                        }
                    }
                });
            });
            if delivered.is_err() {
                let _ = this.update(cx, |desk, cx| {
                    if desk.draft_checks.get(&window).is_some_and(|r| r.id == id) {
                        desk.draft_checks.remove(&window);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}
