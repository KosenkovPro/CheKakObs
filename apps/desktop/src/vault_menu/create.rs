use super::*;
use gpui_component::{Disableable, input::InputEvent};

pub(crate) struct NewVault {
    name: Entity<InputState>,
    parent: Option<Arc<vault::VaultParent>>,
    examples: bool,
    pub(crate) creating: bool,
    selection: u64,
    error: String,
    _input: Subscription,
}

impl Desk {
    pub(super) fn show_new_vault(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || !self.can_leave_recording(cx)
            || !self.guard_window_fields(cx)
        {
            return;
        }
        let lang = self.appearance.language;
        let name = cx.new(|cx| {
            InputState::new(w, cx).placeholder(lang.text("Название хранилища", "Vault name"))
        });
        let subscription = cx.subscribe(&name, |s, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(form) = &mut s.new_vault
            {
                form.error.clear();
                cx.notify();
            }
        });
        name.update(cx, |field, cx| field.focus(w, cx));
        self.new_vault = Some(NewVault {
            name,
            parent: None,
            examples: false,
            creating: false,
            selection: 0,
            error: String::new(),
            _input: subscription,
        });
        cx.notify();
    }

    pub(crate) fn close_new_vault(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.new_vault.as_ref().is_some_and(|f| f.creating) {
            return;
        }
        self.new_vault = None;
        self.focus_document(w, cx);
        cx.notify();
    }

    pub(crate) fn new_vault_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = &self.new_vault else { return };
        if form.creating || form.name.read(cx).is_composing() {
            return;
        }
        match e.keystroke.key.as_str() {
            "escape" => self.close_new_vault(w, cx),
            "enter" if form.name.read(cx).focus_handle(cx).is_focused(w) => {
                self.create_vault(w, cx)
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default();
    }

    fn choose_parent(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.new_vault else {
            return;
        };
        if form.creating || form.name.read(cx).is_composing() {
            return;
        }
        let title = self
            .appearance
            .language
            .text("Выберите родительскую папку", "Choose parent folder");
        if let Some(path) = rfd::FileDialog::new().set_title(title).pick_folder() {
            match self.v.vault_parent(&path) {
                Ok(parent) => {
                    form.parent = Some(Arc::new(parent));
                    form.selection = form.selection.wrapping_add(1);
                    form.error.clear();
                }
                Err(e) => {
                    form.parent = None;
                    form.error = e;
                }
            }
        }
        form.name.update(cx, |field, cx| field.focus(w, cx));
        cx.notify();
    }

    fn create_vault(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.new_vault else { return };
        if form.creating || form.name.read(cx).is_composing() || form.parent.is_none() {
            return;
        }
        let name = form.name.read(cx).value().to_string();
        if form.parent.as_ref().unwrap().destination(&name).is_err() {
            return;
        }
        if self.jump_busy(cx) || !self.guard_main_close(w, cx) || !self.guard_window_fields(cx) {
            return;
        }
        let Some(form) = &mut self.new_vault else {
            return;
        };
        let Some(parent) = form.parent.clone() else {
            return;
        };
        let examples = form.examples.then_some(self.appearance.language);
        let id = form.name.entity_id();
        form.creating = true;
        form.error.clear();
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { parent.create_with_examples(&name, examples) });
        let main = w.window_handle();
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            let _ = main.update(cx, |_, w, cx| {
                let _ = this.update(cx, |s, cx| {
                    let Some(form) = s
                        .new_vault
                        .as_mut()
                        .filter(|f| f.creating && f.name.entity_id() == id)
                    else {
                        return;
                    };
                    match result {
                        Ok(folder) => {
                            s.new_vault = None;
                            s.begin_vault_open(Source::Selected(folder), w, cx);
                        }
                        Err(e) => {
                            form.creating = false;
                            form.error = e;
                            form.name.update(cx, |field, cx| field.focus(w, cx));
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }

    fn mcp_recent_vaults(
        &mut self,
        read: bool,
        op: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use serde_json::json;
        let busy = self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag();
        let recent = self.v.recent_vaults();
        let mut actions = Vec::new();
        if !busy {
            actions.extend(["open", "openFolder"]);
        }
        let Ok(paths) = recent else {
            return if read {
                Ok(json!({"open":false,"openingVault":false,"actions":actions,"recentCount":null}))
            } else {
                Err("Recent vaults unavailable")
            };
        };
        // Bind the index to the exact local order without returning paths or a reusable ID.
        let token =
            crate::mcp_session::digest_hex(&format!("recent:{:p}:{paths:?}", self.vault_session));
        let current = paths.iter().position(|p| self.v.is_current_vault(p));
        if !busy && !paths.is_empty() {
            actions.extend(["forgetRecent", "clearRecent"]);
            if paths.len() > usize::from(current.is_some()) {
                actions.push("openRecent");
            }
        }
        if read {
            return Ok(json!({"open":false,"openingVault":false,"actions":actions,
                "recentCount":paths.len(),"currentIndex":current,"token":token}));
        }
        if !actions.contains(&op) || a["token"] != token || a["reviewed"] != true {
            return Err("Check recent vaults and refresh desktop_new_vault");
        }
        let lang = self.appearance.language;
        let mut expected = json!({"operation":op,"token":token,"reviewed":true});
        let (target, question) = if op == "clearRecent" {
            (
                None,
                lang.text("Очистить список недавних хранилищ?", "Clear recent vaults?"),
            )
        } else {
            let index = a["index"]
                .as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .ok_or("Supply a recent vault index")?;
            expected["index"] = json!(index);
            let path = paths.get(index).ok_or("Unknown recent vault index")?;
            let prompt = if op == "openRecent" {
                if current == Some(index) {
                    return Err("Vault already open");
                }
                lang.text(
                    "Открыть хранилище и завершить текущий сеанс?",
                    "Open vault and end this session?",
                )
            } else {
                lang.text(
                    "Убрать из недавних? Файлы сохранятся.",
                    "Forget recent vault? Files will be kept.",
                )
            };
            (Some(path), prompt)
        };
        if *a != expected {
            return Err("Unexpected recent vault arguments");
        }
        let label = target.map(|p| display_path(p)).unwrap_or_default();
        if rfd::MessageDialog::new()
            .set_parent(&*w)
            .set_title("CheKakObs · MCP")
            .set_description(format!("{question}\n\n{label}"))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            != rfd::MessageDialogResult::Yes
        {
            return Err("Local confirmation declined");
        }
        if !self.v.recent_vaults().is_ok_and(|fresh| fresh == paths) {
            return Err("Recent vaults changed");
        }
        match target {
            Some(path) if op == "openRecent" => {
                self.switch_vault(Some(path.clone()), w, cx);
                return self
                    .opening_vault
                    .as_ref()
                    .map(|_| json!({"openingVault":true}))
                    .ok_or("Vault switch blocked");
            }
            Some(path) => self.v.forget_recent_vault(&paths, path),
            None => self.v.clear_recent_vaults(&paths),
        }
        .map_err(|_| "Could not update recent vaults")?;
        if self.v.name().is_none() {
            self.start_vaults = self.v.recent_vaults().unwrap_or_default();
        }
        cx.notify();
        Ok(json!({"updated":true}))
    }

    pub(crate) fn mcp_new_vault(
        &mut self,
        tool: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use crate::mcp_session::{check_parameters, digest_hex};
        use serde_json::json;
        let read = tool == "desktop_new_vault";
        let op = a["operation"].as_str().unwrap_or_default();
        let Some(form) = self.new_vault.as_ref() else {
            if let Some(opening) = &self.opening_vault {
                let token = digest_hex(&format!(
                    "opening:{:p}:{}",
                    opening.cancelled, opening.request_id
                ));
                if read {
                    return Ok(json!({"open":false,"openingVault":true,"token":token,
                        "actions":["cancelOpening"]}));
                }
                if op != "cancelOpening" || a != &json!({"operation":op,"token":token}) {
                    return Err("Refresh desktop_new_vault before cancelling");
                }
                self.cancel_vault_open(w, cx);
                return Ok(json!({"open":false,"openingVault":false}));
            }
            if read || matches!(op, "openRecent" | "forgetRecent" | "clearRecent") {
                return self.mcp_recent_vaults(read, op, a, w, cx);
            }
            if op == "openFolder"
                && a.as_object().is_some_and(|o| o.len() == 1)
                && !cx.has_active_drag()
            {
                self.action(Cmd::Folder, w, cx);
                return Ok(json!({"openingVault":self.opening_vault.is_some()}));
            }
            if op != "open" || a.as_object().is_none_or(|o| o.len() != 1) || cx.has_active_drag() {
                return Err("Open the new vault form first");
            }
            self.show_new_vault(w, cx);
            return self
                .new_vault
                .as_ref()
                .map(|_| json!({"open":true}))
                .ok_or("Finish the current operation first");
        };
        let field = form.name.read(cx);
        let value = field.value();
        let busy = form.creating || field.is_composing();
        let mut state = json!({
            "open":true,"creating":form.creating,"composing":field.is_composing(),
            "name":(value.len() <= 1024).then_some(value.as_ref()),
            "nameBytes":value.len(),"examples":form.examples,
            "language":self.appearance.language.key(),
            "parentSelected":form.parent.is_some(),
            "validDestination":form.parent.as_ref().is_some_and(|p| p.destination(&value).is_ok()),
            "hasError":!form.error.is_empty(),"localFolderSelection":true,
            "actions":if busy {vec![]} else {vec!["name","examples","focus","cancel","chooseParent"]}
        });
        if !busy && state["validDestination"] == true && state["name"].is_string() {
            state["actions"]
                .as_array_mut()
                .unwrap()
                .push(json!("create"));
        }
        let token = digest_hex(&format!(
            "{:?}/{}/{state}/{value}",
            form.name.entity_id(),
            form.selection
        ));
        if read {
            state["token"] = json!(token);
            return Ok(state);
        }
        if busy || a["token"] != token || cx.has_active_drag() {
            return Err("Wait for input and refresh desktop_new_vault");
        }
        check_parameters(
            a,
            match op {
                "name" => &["name"],
                "examples" => &["enabled"],
                "create" => &["reviewed"],
                _ => &[],
            },
        )?;
        match op {
            "name" => {
                let name = a["name"]
                    .as_str()
                    .filter(|s| {
                        s.encode_utf16().count() <= 255
                            && !s.contains(['/', '\\'])
                            && !s.chars().any(char::is_control)
                    })
                    .ok_or("Use a single folder name")?;
                form.name
                    .clone()
                    .update(cx, |input, cx| input.set_value(name.to_owned(), w, cx));
            }
            "examples" => {
                let enabled = a["enabled"].as_bool().ok_or("Expected enabled")?;
                let f = self.new_vault.as_mut().ok_or("Refresh desktop_new_vault")?;
                f.examples = enabled;
                f.error.clear();
            }
            "focus" => form.name.clone().update(cx, |input, cx| input.focus(w, cx)),
            "cancel" => self.close_new_vault(w, cx),
            "chooseParent" => self.choose_parent(w, cx),
            "create"
                if a["reviewed"] == true
                    && state["validDestination"] == true
                    && state["name"].is_string() =>
            {
                self.create_vault(w, cx);
                if !self.new_vault.as_ref().is_some_and(|v| v.creating) {
                    return Err("Finish pending edits and review the vault form again");
                }
            }
            _ => {
                return Err(
                    "Choose an available action and review the destination before creation",
                );
            }
        }
        cx.notify();
        Ok(json!({"open":self.new_vault.is_some()}))
    }

    pub(crate) fn new_vault_view(&self, form: &NewVault, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let value = form.name.read(cx).value();
        let target = form.parent.as_ref().map(|p| p.destination(&value));
        let enabled = !form.creating && matches!(target, Some(Ok(_)));
        let destination = match target {
            Some(Ok(path)) => display_path(&path),
            Some(Err(e)) if !value.is_empty() => e,
            _ => form.parent.as_ref().map_or_else(
                || lang.text("Папка не выбрана", "No folder selected").into(),
                |p| display_path(p.folder()),
            ),
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000066))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("new-vault-form")
                    .bg(self.panel())
                    .rounded_lg()
                    .shadow_lg()
                    .w(px(480.))
                    .max_w_full()
                    .max_h_full()
                    .overflow_y_scroll()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(lang.text("Новое хранилище", "New vault")),
                    )
                    .child(div().text_sm().child(lang.text(
                        "В выбранной папке появится новая папка для заметок.",
                        "A new folder for notes will be created inside the selected folder.",
                    )))
                    .child(Input::new(&form.name).disabled(form.creating))
                    .child(
                        gpui_component::checkbox::Checkbox::new("new-vault-examples")
                            .checked(form.examples)
                            .disabled(form.creating)
                            .label(lang.text("Добавить учебные материалы", "Include starter files"))
                            .on_click(cx.listener(|s, checked: &bool, _, cx| {
                                if let Some(f) = s.new_vault.as_mut().filter(|f| !f.creating) {
                                    f.examples = *checked;
                                    f.error.clear();
                                    cx.notify();
                                }
                            })),
                    )
                    .when(form.examples, |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(self.muted_text())
                                .child(lang.text(
                                    "Две заметки, холст и таблица. Начните с «01 Начало».",
                                    "Two notes, a canvas and a table. Open “01 Start here” first.",
                                )),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(lang.text("Расположение", "Location"))
                            .child(
                                Button::new("new-vault-parent")
                                    .disabled(form.creating)
                                    .label(lang.text("Выбрать…", "Browse…"))
                                    .on_click(cx.listener(|s, _, w, cx| s.choose_parent(w, cx))),
                            ),
                    )
                    .child(
                        div()
                            .id("new-vault-destination")
                            .text_sm()
                            .bg(self.selected())
                            .p_2()
                            .rounded_md()
                            .overflow_x_scroll()
                            .whitespace_nowrap()
                            .child(destination),
                    )
                    .when(!form.error.is_empty(), |d| {
                        d.child(div().text_sm().child(form.error.clone()))
                    })
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .justify_end()
                            .child(
                                Button::new("new-vault-cancel")
                                    .disabled(form.creating)
                                    .ghost()
                                    .label(lang.text("Отмена", "Cancel"))
                                    .on_click(cx.listener(|s, _, w, cx| s.close_new_vault(w, cx))),
                            )
                            .child(
                                Button::new("new-vault-create")
                                    .disabled(!enabled)
                                    .label(if form.creating {
                                        lang.text("Создание…", "Creating…")
                                    } else {
                                        lang.text("Создать и открыть", "Create and open")
                                    })
                                    .on_click(cx.listener(|s, _, w, cx| s.create_vault(w, cx))),
                            ),
                    ),
            )
    }
}
