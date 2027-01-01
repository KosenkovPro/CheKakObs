use super::*;
use serde_json::{Value, json};
use vault::launch::{Callback, Hook};

impl Desk {
    fn ask_handoff(&self, description: &str) -> bool {
        rfd::MessageDialog::new()
            .set_title("CheKakObs")
            .set_description(description)
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show()
            == rfd::MessageDialogResult::Ok
    }

    pub(super) fn offer_callback(
        &mut self,
        callback: Option<&Callback>,
        path: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(callback) = callback else { return };
        let lang = self.appearance.language;
        let Ok(url) = callback.for_note(&self.v, path) else {
            self.status
                .push_str(lang.text(" · ссылка не отправлена", " · link not sent"));
            return;
        };
        let Some(absolute) = self.v.tree_absolute_path(path) else {
            return;
        };
        let question = lang.text(
            "Открыть внешний адрес и передать имя заметки, ссылку Obsidian и полный путь к файлу?",
            "Open this external address and share the note name, Obsidian link and full file path?",
        );
        if self.ask_handoff(&format!(
            "{question}\n\n{}\n\n{absolute}",
            callback.endpoint()
        )) {
            cx.open_url(&url);
        }
    }

    pub(super) fn hook_preview(&self, hook: &Hook) -> vault::Result<Value> {
        if let Some(tab) = self.visible_note() {
            let path = &tab.n.path;
            let markdown = Hook::markdown(&self.v, path)?;
            Ok(
                json!({"action":"hook-get-address","path":path,"markdown":markdown,
                "callback":hook.success.as_ref().map(Callback::endpoint),"sharesAbsolutePath":hook.success.is_some(),
                "writesClipboard":hook.success.is_none(),"consentRequired":true}),
            )
        } else if let Some(error) = &hook.error {
            Ok(
                json!({"action":"hook-get-address","error":"noActiveNote","callback":error.endpoint(),"consentRequired":true}),
            )
        } else {
            Err("Нет активной заметки".into())
        }
    }

    pub(super) fn hook_address(
        &mut self,
        hook: &Hook,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        if let Some(tab) = self.visible_note() {
            let path = tab.n.path.clone();
            if hook.success.is_some() {
                self.offer_callback(hook.success.as_ref(), &path, cx);
            } else {
                let link = Hook::markdown(&self.v, &path)?;
                let prompt = lang.text(
                    "Скопировать Markdown-ссылку на открытую заметку в буфер обмена?",
                    "Copy a Markdown link to the current note to the clipboard?",
                );
                if self.ask_handoff(&format!("{prompt}\n\n{path}")) {
                    cx.write_to_clipboard(ClipboardItem::new_string(link));
                    self.status = lang.text("Ссылка скопирована", "Link copied").into();
                }
            }
        } else if let Some(error) = &hook.error {
            let prompt = lang.text(
                "Нет открытой заметки. Передать сообщение об этом по внешнему адресу?",
                "No active note. Send an error to this external address?",
            );
            if self.ask_handoff(&format!("{prompt}\n\n{}", error.endpoint())) {
                cx.open_url(&error.no_note());
            }
        } else {
            return Err(lang.text("Нет активной заметки", "No active note").into());
        }
        Ok(())
    }
}
