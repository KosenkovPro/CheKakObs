use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

struct NoteChange {
    path: String,
    revision: String,
    id: String,
    note: String,
    note_revision: String,
    line: u64,
    checked: bool,
}

impl NoteChange {
    fn resolve(&self, d: &Desk, cx: &App) -> Option<vault::Task> {
        if !d.workspace.canvas || d.mcp_dialog_open() || d.jump_busy(cx) {
            return None;
        }
        let v = d.board.as_ref().filter(|v| {
            v.path == self.path
                && v.data.file_revision() == self.revision
                && v.mcp_idle()
                && !v.read_only
        })?;
        let card = v.previews.get(&self.id)?;
        card.note_tasks
            .iter()
            .find(|(_, t)| {
                t.path == self.note
                    && t.file_revision() == self.note_revision
                    && u64::from(t.row) + 1 == self.line
                    && t.done != self.checked
            })
            .map(|(_, t)| t.clone())
    }
}

impl Desk {
    pub(super) fn click_note_task(
        &mut self,
        id: String,
        task: &vault::Task,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = self.board.as_ref() else { return };
        let change = NoteChange {
            path: v.path.clone(),
            revision: v.data.file_revision().into(),
            id,
            note: task.path.clone(),
            note_revision: task.file_revision().into(),
            line: u64::from(task.row) + 1,
            checked: !task.done,
        };
        let source = w.window_handle();
        let apply = move |d: &mut Desk, w: &mut Window, cx: &mut Context<Self>| {
            if d.commit_note_task(change, Some(source), w, cx).is_err() {
                d.status="Не удалось изменить задачу. Проверьте версии холста и заметки и сохраните открытые изменения".into();
                d.poll_boards(cx);
                cx.notify();
            }
        };
        if let Some(host) = &self.file_host {
            host.with_owner(apply, cx)
        } else {
            apply(self, w, cx)
        }
    }

    pub(crate) fn mcp_canvas_note_task(
        &mut self,
        a: &Value,
        source: Option<AnyWindowHandle>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let text = |key: &str| {
            a[key]
                .as_str()
                .map(str::to_owned)
                .ok_or("Missing task source")
        };
        let change = NoteChange {
            path: text("path")?,
            revision: text("revision")?,
            id: text("node")?,
            note: text("notePath")?,
            note_revision: text("noteRevision")?,
            line: a["line"].as_u64().ok_or("Missing line")?,
            checked: a["checked"].as_bool().ok_or("Missing checked")?,
        };
        self.commit_note_task(change, source, w, cx)
    }

    // Always write through the owner, which holds all open editor buffers.
    fn commit_note_task(
        &mut self,
        change: NoteChange,
        source: Option<AnyWindowHandle>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if self.file_host.is_some()
            || !self.workspace.canvas
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
        {
            return Err("Workspace busy");
        }
        let task = if let Some(child) = self
            .files_out
            .links(&change.path)
            .iter()
            .find(|child| source.is_none_or(|h| h == child.window))
        {
            change.resolve(child.view.read(cx), cx)
        } else if source.is_none_or(|h| h == w.window_handle())
            && !self.active_file_parked(&change.path)
        {
            change.resolve(self, cx)
        } else {
            None
        }
        .ok_or("Refresh Canvas tasksFor and check the desired state")?;
        if !matches!(
            self.v.board_if_changed(&change.path, &change.revision),
            Ok(None)
        ) {
            return Err("Canvas changed on disk");
        }
        let next = self
            .apply_canvas_note_task(task, w, cx)
            .ok_or("Note changed or busy. Save pending edits and refresh tasksFor")?;
        Ok(
            json!({"applied":true,"notePath":next.path,"noteRevision":next.file_revision(),"line":change.line,"checked":next.done,"revision":change.revision}),
        )
    }
}
