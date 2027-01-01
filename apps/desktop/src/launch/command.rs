//! Requests from ckobs are resolved against the live main window.
//! Only the command ID crosses the launch channel. Never accept a title,
//! invocation parameters or a caller-supplied confirmation.
use super::*;

impl Desk {
    pub(super) fn launch_command(
        &mut self,
        id: &str,
        vault: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let lang = self.appearance.language;
        if self.mcp_dialog_open() || self.jump_busy(cx) {
            return Err(lang
                .text(
                    "Завершите текущее действие",
                    "Finish the current operation first",
                )
                .into());
        }
        let builtin = hotkeys::import::builtin(id);
        let id = builtin.map_or(id, |c| c.id);
        let (cmd, title) = if let Some(command) = builtin {
            (
                command.action(),
                command.view_title(lang, self.command_view()).to_owned(),
            )
        } else if let Some(name) = self
            .layouts
            .named
            .keys()
            .find(|name| hotkeys::layout_command_id(&self.layouts, name) == id)
        {
            (
                Cmd::LoadLayout(name.clone()),
                format!(
                    "{} «{name}»",
                    lang.text("Открыть раскладку", "Open workspace")
                ),
            )
        } else {
            return Err(lang.text("Команда не найдена", "Command not found").into());
        };
        if !self.enabled(&cmd) {
            return Err(format!(
                "{} · {title}",
                lang.text("Команда недоступна", "Command unavailable")
            ));
        }
        if hotkeys::command_needs_review(id) {
            let question = lang.text(
                "Выполнить команду из командной строки?",
                "Run this command from the command line?",
            );
            let location = lang.text("Хранилище", "Vault");
            let mut description = format!("{question}\n\n{title} ({id})\n{location} · {vault}");
            if let Some(path) = self.reference_path() {
                description.push_str(&format!("\n{} · {path}", lang.text("Документ", "Document")));
            }
            if rfd::MessageDialog::new()
                .set_title("CheKakObs · ckobs")
                .set_description(description)
                .set_buttons(rfd::MessageButtons::OkCancel)
                .show()
                != rfd::MessageDialogResult::Ok
            {
                return Ok(());
            }
        }
        self.remember_command(&cmd);
        self.action(cmd, w, cx);
        cx.notify();
        Ok(())
    }
}
