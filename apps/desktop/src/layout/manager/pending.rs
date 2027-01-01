use super::*;

pub(super) struct Entry {
    pub(super) path: String,
    pub(super) kind: &'static str,
    detached: bool,
    pub(super) blocked: bool,
    pub(super) dirty: bool,
    pub(super) label: &'static str,
    save: Option<serde_json::Value>,
}

impl Entry {
    pub(super) fn record(&self) -> serde_json::Value {
        serde_json::json!({"path":self.path, "kind":self.kind, "detached":self.detached,
            "blocked":self.blocked, "dirty":self.dirty, "save":self.save})
    }
}

impl Desk {
    pub(super) fn layout_pending(&self, details: bool, cx: &App) -> Vec<Entry> {
        let lang = self.appearance.language;
        // A closed editor needs recovery protection, never a note write.
        let mut rows = Vec::new();
        for (t, closed) in self.save_owners() {
            let Some(label) = self.save_label(t, cx) else {
                continue;
            };
            let composing = t.e.read(cx).is_composing();
            // The handoff rechecks the disk and draft and may still fail.
            // A protected, closed source alone does not prevent switching.
            let blocked = composing
                || t.opening
                || if closed {
                    t.committed_dirty(cx) || t.draft.is_none()
                } else {
                    t.conflict.is_some()
                };
            let save = details.then(|| {
                let mut state = self.save_snapshot(t, cx);
                state["opening"] = t.opening.into();
                state["sourceClosed"] = closed.into();
                // An unencodable edit still invalidates an agent's previous review.
                if state["bufferRevision"].is_null() {
                    state["bufferDigest"] =
                        crate::mcp_session::digest_hex(&t.e.read(cx).committed_text().to_string())
                            .into();
                }
                state
            });
            rows.push(Entry {
                path: t.n.path.clone(),
                kind: "note",
                detached: t.popout.is_some(),
                blocked,
                dirty: self.buffer_dirty(t, cx),
                label: if closed {
                    lang.text(
                        "Связанная заметка · восстановление",
                        "Linked note · recovery",
                    )
                } else {
                    label
                },
                save,
            });
        }
        let mut add = |path: &str, kind, detached, label| {
            rows.push(Entry {
                path: path.to_owned(),
                kind,
                detached,
                blocked: true,
                dirty: false,
                label,
                save: None,
            });
        };
        if let Some(id) = self.pending_property(cx) {
            let path = self
                .tabs
                .iter()
                .find(|t| t.e.entity_id() == id)
                .map_or("", |t| t.n.path.as_str());
            add(path, "property", false, lang.text("Свойство", "Property"));
        }
        for handle in &self.popouts {
            let Some(view) = handle
                .downcast::<Root>()
                .and_then(|h| h.read(cx).ok())
                .and_then(|root| root.view().clone().downcast::<crate::popout::Popout>().ok())
            else {
                add(
                    "",
                    "unavailableWindow",
                    true,
                    lang.text("Нет доступа к окну", "Window unavailable"),
                );
                continue;
            };
            let popout = view.read(cx);
            if popout.blank_composing(cx) {
                add(
                    "",
                    "blankInput",
                    true,
                    lang.text("Ввод в новой вкладке", "Composing in new tab"),
                );
            }
            if let Some(path) = popout.pending_field_path(cx) {
                add(path, "property", true, lang.text("Свойство", "Property"));
            }
        }
        for (path, detached) in self.pending_embedded_bases() {
            add(
                path,
                "embeddedBase",
                detached,
                lang.text("Встроенная база", "Embedded Base"),
            );
        }
        for (desk, detached) in std::iter::once((self, false)).chain(
            self.files_out
                .values()
                .map(|link| (link.view.read(cx), true)),
        ) {
            if let Some(path) = desk.pending_canvas_path(cx) {
                add(path, "canvas", detached, "Canvas");
            }
            if let Some(path) = desk.pending_base_path() {
                add(path, "base", detached, "Bases");
            }
        }
        rows.sort_by(|a, b| {
            (!a.blocked, &a.path, a.kind, a.detached)
                .cmp(&(!b.blocked, &b.path, b.kind, b.detached))
        });
        rows
    }

    pub(super) fn layout_pending_line(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let rows = self.layout_pending(false, cx);
        let first = rows.first()?;
        let lang = self.appearance.language;
        let blocked = rows.iter().filter(|r| r.blocked).count();
        let dirty = rows.iter().filter(|r| r.dirty).count();
        let title = format!(
            "{} · {dirty}    {} · {blocked}",
            lang.text("Несохранённые заметки", "Unsaved notes"),
            lang.text("Требуют внимания", "Need attention")
        );
        let describe = |r: &Entry| {
            let mut description = r.label.to_owned();
            if r.detached {
                description.push_str(lang.text(" (отдельное окно)", " (separate window)"));
            }
            if !r.path.is_empty() {
                description.push_str(" · ");
                description.push_str(&r.path);
            }
            description
        };
        let line = format!("{title}    {}", describe(first));
        let mut tip = rows
            .iter()
            .take(10)
            .map(describe)
            .collect::<Vec<_>>()
            .join("\n");
        if rows.len() > 10 {
            tip.push_str(&format!("\n… +{}", rows.len() - 10));
        }
        Some(
            div()
                .id("layout-pending")
                .text_sm()
                .truncate()
                .when(blocked > 0, |d| d.text_color(self.accent()))
                .child(line)
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                }),
        )
    }
}
