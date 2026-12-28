use super::*;

impl Desk {
    pub(super) fn history_pairs(&self, tab: &Tab, cx: &App) -> [bool; 2] {
        [true, false].map(|undo| self.paired_step(tab, undo, cx).is_some())
    }

    pub(super) fn mcp_history(
        &mut self,
        id: EntityId,
        undo: bool,
        args: &Value,
        view: BufferView,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == id)
            .ok_or("Editor closed")?;
        let name = if undo { "desktop_undo" } else { "desktop_redo" };
        self.mcp_buffer_for(tab, &tab.e, name, args, None, None, view, w, cx)?;
        let destination = self
            .paired_step(tab, undo, cx)
            .map(|(_, pair)| pair.target().to_owned());
        let editor = tab.e.clone();
        let revision = editor.read(cx).editor_history().0;
        editor.update(cx, |e, cx| e.focus(w, cx));
        let state = editor.read(cx);
        if !state.focus_handle(cx).is_focused(w) || state.editor_history().0 != revision {
            return Err("Editor focus or history changed. Refresh desktop_editor");
        }
        if let Some(path) = destination {
            if !self.replay_wiki_history(undo, false, w, cx) {
                return Err("Paired replay failed. Inspect both notes before continuing.");
            }
            w.refresh();
            return Ok(json!({"dispatched":true,"applied":true,"pairedDestination":path}));
        }
        if !editor.update(cx, |e, cx| e.replay_editor_step(revision, undo, w, cx)) {
            return Err("History changed. Refresh desktop_editor");
        }
        w.refresh();
        Ok(json!({"dispatched":true,"applied":true}))
    }
}
