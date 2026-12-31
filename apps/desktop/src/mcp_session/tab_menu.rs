use super::*;

impl Desk {
    // Use the rendered row order and captions. Dispatch still goes through
    // resolve_command, including its access and expectedAction checks.
    pub(super) fn tab_menu_snapshot(
        &self,
        views: &mut tab_search::Views,
        available: impl Fn(&Cmd) -> bool,
        cx: &App,
    ) -> Reply {
        if !self.tab_menu {
            return Err("Open the main tab menu first");
        }
        tab_search::Views::guard_tabs(self, cx)?;
        let view = views
            .menu_view(self)
            .ok_or("Select a main document, web or start tab")?;
        let state = self.command_view();
        let items: Vec<_> = self
            .document_menu_rows(cx)
            .into_iter()
            .map(|(_, label, cmd)| {
                let window = match &cmd {
                    Cmd::ToWindow(h) => Some(format!("{:?}", h.window_id())),
                    _ => None,
                };
                // Toggle the open menu instead of sending a generic cancel.
                let action = if matches!(cmd, Cmd::Cancel) {
                    Cmd::Menu
                } else {
                    cmd
                };
                let id = hotkeys::Command::lookup(&action).map(|c| c.id);
                json!({"title":label,"id":id,"window":window,
                "canExecute":id.is_some() && available(&action),
                "nextAction":id.and_then(|key|state.next(key))})
            })
            .collect();
        let revision = self.visible_note().map(|t| &t.n.rev);
        let token = digest_hex(
            &json!([
                format!("{:p}", Arc::as_ptr(&self.vault_session)),
                view,
                revision,
                items
            ])
            .to_string(),
        );
        Ok(json!({"view":view,"items":items,"token":token}))
    }
}
