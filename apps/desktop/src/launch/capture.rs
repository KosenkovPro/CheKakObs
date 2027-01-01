use super::*;
use crate::proposal::Review;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use vault::launch::{Capture, CapturePlan};

pub(crate) struct UriReview {
    req: Capture,
    plan: CapturePlan,
    token: String,
    focus: FocusHandle,
    pub(crate) origin: Option<popout::DailyOrigin>,
}

pub(super) fn details(p: &CapturePlan) -> Value {
    let pane = p.pane.name();
    json!({"action":p.action,"templateRevision":p.template_revision,"operation":p.operation,"path":p.path,"revision":p.revision,
        "spacing":p.spacing,"yamlBefore":p.header_change().map(|h|h.0),"yamlAfter":p.header_change().map(|h|h.1),
        "insert":p.insert,"line":p.line,"byteOffset":p.offset,"heading":p.heading,
        "callback":p.callback_endpoint,"foldersToCreate":p.folders,"replacedBody":p.replaced_body(),"contextBefore":p.before,"contextAfter":p.after,"silent":p.silent,"paneType":pane})
}

impl Desk {
    pub(super) fn clipboard_target(&self, req: &Capture) -> vault::Result<String> {
        self.v.capture_path(
            req,
            &self.workspace.journal,
            &self.workspace.new_note_folder,
            self.note_origin().as_deref(),
        )
    }

    pub(super) fn clipboard_capture(
        &self,
        req: &mut Capture,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<Option<CapturePlan>> {
        if self.mcp_dialog_open() || self.jump_busy(cx) || self.recovery_in_progress() {
            return Err("Завершите текущее действие перед чтением буфера обмена".into());
        }
        let path = self.clipboard_target(req)?;
        let lang = self.appearance.language;
        let vault = self.v.name().ok_or("Хранилище не открыто")?;
        let prompt=lang.text("Прочитать текст буфера обмена для предпросмотра? Открытая проверка будет доступна подключённому MCP-клиенту. Запись потребует отдельного подтверждения.","Read clipboard text for preview? A connected MCP client can inspect the open review. Saving requires separate confirmation.");
        if rfd::MessageDialog::new()
            .set_title("CheKakObs")
            .set_description(format!("{prompt}\n\n{vault} / {path}"))
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show()
            != rfd::MessageDialogResult::Ok
        {
            return Ok(None);
        }
        w.activate_window();
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .ok_or_else(|| lang.text("Нет текста в буфере обмена", "No clipboard text"))?;
        req.supply_clipboard(&text)?;
        let plan = self.capture_plan(req, cx)?;
        if plan.path != path || plan.operation == "open" {
            return Err("Цель изменилась. Откройте ссылку повторно".into());
        }
        Ok(Some(plan))
    }

    pub(super) fn capture_plan(&self, req: &Capture, cx: &App) -> vault::Result<CapturePlan> {
        let plan = self.v.prepare_capture(
            req,
            &self.workspace.journal,
            &self.workspace.new_note_folder,
            self.note_origin().as_deref(),
        )?;
        if plan.operation == "open" {
            return Ok(plan);
        }
        if let Some((path, revision)) = plan.template_source() {
            self.check_template_editor(path, revision, cx)?;
        }
        if self.linked_sources.values().any(|t| t.n.path == plan.path) {
            return Err("Верните заметку в редактор перед вставкой".into());
        }
        if let Some(t) = self.tabs.iter().find(|t| t.n.path == plan.path) {
            let state = t.e.read(cx);
            if t.opening
                || t.conflict.is_some()
                || t.draft.is_some()
                || state.is_composing()
                || !state.is_editable()
                || t.popout.is_some()
                || state.value().as_ref() != t.n.text
                || plan.revision.as_ref() != Some(&t.n.rev)
                || self
                    .pending_save
                    .as_ref()
                    .is_some_and(|p| p.contains(t.e.entity_id()))
            {
                return Err("Сохраните заметку и верните её в главное окно перед вставкой".into());
            }
        }
        Ok(plan)
    }

    pub(crate) fn prepare_property_daily(
        &mut self,
        date: &str,
        expected: &str,
        origin: Option<popout::DailyOrigin>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let req = Capture::property_daily(date)?;
        let plan = self.capture_plan(&req, cx)?;
        if plan.path != expected || plan.operation != "create" {
            return Err(self
                .appearance
                .language
                .text(
                    "Путь изменился. Обновите свойства",
                    "Path changed. Refresh properties",
                )
                .into());
        }
        self.show_uri_review(req, plan, origin, w, cx)
    }

    pub(super) fn show_uri_review(
        &mut self,
        req: Capture,
        plan: CapturePlan,
        origin: Option<popout::DailyOrigin>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.mcp_dialog_open() || self.jump_busy(cx) || self.recovery_in_progress() {
            return Err("Завершите текущее действие перед открытием ссылки".into());
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let token = crate::mcp_session::digest_hex(
            &json!([
                format!("{:p}", Arc::as_ptr(&self.vault_session)),
                NEXT.fetch_add(1, Ordering::Relaxed),
                details(&plan)
            ])
            .to_string(),
        );
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        self.proposal = Some(Review::Uri(Box::new(UriReview {
            req,
            plan,
            token,
            origin,
            focus,
        })));
        cx.notify();
        Ok(())
    }

    fn finish_uri_review(
        &mut self,
        token: &str,
        apply: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let Some(Review::Uri(p)) = &self.proposal else {
            return Err("Проверка закрыта".into());
        };
        if p.token != token {
            return Err("Проверка изменилась".into());
        }
        let Some(Review::Uri(review)) = self.proposal.take() else {
            unreachable!()
        };
        self.focus_document(w, cx);
        cx.notify();
        if !apply {
            if let Some(source) = review.origin {
                source.restore_focus(self, cx);
            }
            return Ok(());
        }
        if self.mcp_dialog_open() || self.jump_busy(cx) || self.recovery_in_progress() {
            return Err("Завершите текущее действие и откройте ссылку повторно".into());
        }
        if review
            .origin
            .as_ref()
            .is_some_and(|origin| !origin.current(self))
        {
            return Err(self
                .appearance
                .language
                .text(
                    "Исходная вкладка изменилась. Откройте календарь заново",
                    "Original tab changed. Reopen the calendar",
                )
                .into());
        }
        let plan = self.capture_plan(&review.req, cx)?;
        if details(&plan) != details(&review.plan) {
            return Err("Путь или заметка изменились. Откройте ссылку повторно".into());
        }
        if let Some(tab) = self.tabs.iter().find(|t| t.n.path == plan.path) {
            let edit = plan.edit(&tab.n.text)?;
            let editor = tab.e.clone();
            if !editor.update(cx, |field, cx| {
                field.replace_exact_edit(edit.range, edit.text, w, cx)
            }) {
                return Err("Редактор отклонил вставку".into());
            }
            if !self.sync(w, cx) {
                return Err(
                    "Текст вставлен в редактор. Проверьте сохранение, не повторяйте вставку".into(),
                );
            }
        } else {
            Arc::make_mut(&mut self.v).save_capture(&plan)?;
            self.after_notes_changed([plan.path.clone()].into(), cx);
        }
        self.status = format!(
            "{} · {}",
            self.appearance
                .language
                .text("Заметка сохранена", "Note saved"),
            plan.path
        );
        self.offer_callback(review.req.success.as_ref(), &plan.path, cx);
        if let Some(origin) = review.origin {
            // Saving succeeded even if the destination window cannot display it.
            if let Err(message) = origin.open(self, plan.path, w, cx) {
                self.status = format!("{} · {message}", self.status);
            }
            return Ok(());
        }
        if !plan.silent {
            let action = Action::Open {
                file: plan.path,
                exact: true,
                absolute: false,
                pane: plan.pane,
            };
            if let Err(message) = self.apply_request(
                Request {
                    vault: None,
                    action,
                },
                w,
                cx,
            ) {
                self.status = format!("{} · {message}", self.status);
            }
        }
        Ok(())
    }

    pub(crate) fn mcp_uri_review(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let Some(Review::Uri(review)) = &self.proposal else {
            return Err("No URI review open");
        };
        if name == "desktop_uri_review" {
            let mut item = details(&review.plan);
            item["token"] = json!(review.token);
            if let Some(date) = review.req.property_date() {
                item["propertyDate"] = json!(date);
                item["returnToWindow"] = json!(review.origin.is_some());
                item["sourceStale"] =
                    json!(review.origin.as_ref().is_some_and(|o| !o.current(self)));
            }
            return Ok(item);
        }
        if a["token"] != review.token || a["path"] != review.plan.path {
            return Err("Refresh desktop_uri_review");
        }
        let confirm = match a["operation"].as_str() {
            Some("confirm") => true,
            Some("cancel") => false,
            _ => return Err("Unknown operation"),
        };
        let token = review.token.clone();
        if let Err(message) = self.finish_uri_review(&token, confirm, w, cx) {
            self.status = message;
            return Err("URI review closed. Inspect desktop_state and buffer before retrying.");
        }
        Ok(json!({"saved":confirm,"closed":true}))
    }

    pub(crate) fn uri_review_view(
        &self,
        review: &UriReview,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let lang = self.appearance.language;
        let p = &review.plan;
        let title = match p.operation {
            "overwrite" => lang.text("Заменить текст заметки", "Replace note body"),
            "append" => lang.text("Добавить в конец", "Append"),
            "prepend" => lang.text("Вставить в начало", "Prepend"),
            _ => lang.text("Создать заметку", "Create note"),
        };
        let button = |apply: bool, label: &'static str| {
            let token = review.token.clone();
            div()
                .id(if apply { "uri-confirm" } else { "uri-dismiss" })
                .role(Role::Button)
                .aria_label(label)
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .bg(if apply {
                    self.accent()
                } else {
                    self.selected()
                })
                .when(apply, |b| b.text_color(rgb(0xffffff)))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    if let Err(message) = s.finish_uri_review(&token, apply, w, cx) {
                        s.status = message;
                        cx.notify();
                    }
                }))
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .track_focus(&review.focus)
            .bg(rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded_lg()
                    .shadow_lg()
                    .bg(self.panel())
                    .w_full()
                    .h_full()
                    .max_w(px(680.))
                    .max_h(px(540.))
                    .child(div().text_xl().child(match review.req.property_date() {
                        Some(date) => {
                            format!("{} · {date}", lang.text("Ежедневная заметка", "Daily note"))
                        }
                        None => lang.text("Заметка из ссылки", "Note from URI").to_owned(),
                    }))
                    .when_some(review.origin.as_ref(), |d, source| {
                        d.child(div().text_sm().child(if source.current(self) {
                            lang.text("Открыть в исходном окне", "Open in original window")
                        } else {
                            lang.text(
                                "Исходная вкладка изменилась. Отмените создание",
                                "Original tab changed. Cancel creation",
                            )
                        }))
                    })
                    .child(div().text_sm().child(lang.text(
                        "Проверьте путь и текст перед сохранением.",
                        "Review the path and text before saving.",
                    )))
                    .child(
                        div()
                            .id("uri-content")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(div().text_color(self.accent()).child(p.path.clone()))
                            .when_some(p.callback_endpoint.clone(),|d,address|d.child(div().text_sm().child(lang.text("После записи появится отдельный запрос на передачу ссылки и пути","After saving, a separate prompt will ask to share the link and path"))).child(div().text_sm().child(address)))
                            .when(!p.folders.is_empty(),|d|{
                                d.child(div().text_sm().child(lang.text("Будут созданы папки","Folders to create")))
                                    .children(p.folders.iter().map(|name|div().text_sm().child(name.clone())))
                            })
                            .when_some(p.heading.clone(), |d, h| d.child(format!("# {h}")))
                            .child(div().text_sm().py_2().child(format!(
                                "{title} · {} {} · {} {}",
                                lang.text("Строка", "Line"),
                                p.line,
                                p.insert.chars().count(),
                                lang.text("симв.", "characters")
                            )))
                            .when_some(p.replaced_body(),|d,old|{
                                d.child(div().text_sm().child(lang.text("Будет удалён весь прежний текст. Свойства YAML сохранятся.","All previous body text will be removed. YAML properties will be preserved.")))
                                .child(div().py_2().text_color(self.muted_text()).child(old.to_owned()))
                                .child(div().text_sm().text_color(self.accent()).child(lang.text("Новый текст","Replacement text")))
                            })
                            .when_some(p.header_change(), |d, (old, new)| {
                                d.child(div().text_sm().child(
                                    lang.text("Свойства до изменения", "Previous properties"),
                                ))
                                .child(
                                    div()
                                        .py_2()
                                        .text_color(self.muted_text())
                                        .child(old.to_owned()),
                                )
                                .child(div().text_sm().child(
                                    lang.text("Свойства после изменения", "Updated properties"),
                                ))
                                .child(
                                    div()
                                        .p_3()
                                        .bg(self.selected())
                                        .rounded_md()
                                        .child(new.to_owned()),
                                )
                            })
                            .when(!p.before.is_empty(), |d| {
                                d.child(
                                    div()
                                        .py_2()
                                        .text_sm()
                                        .text_color(self.muted_text())
                                        .child(p.before.clone()),
                                )
                            })
                            .child(div().p_3().bg(self.selected()).rounded_md().child(
                                if p.insert.is_empty() && p.header_change().is_some() {
                                    lang.text("Только свойства", "Properties only").to_owned()
                                } else if p.insert.is_empty() {
                                    lang.text("Пустая заметка", "Empty note").to_owned()
                                } else {
                                    p.insert.replace('\t', "⇥   ").replace('\n', "↵\n")
                                },
                            ))
                            .when(!p.after.is_empty(), |d| {
                                d.child(
                                    div()
                                        .py_2()
                                        .text_sm()
                                        .text_color(self.muted_text())
                                        .child(p.after.clone()),
                                )
                            }),
                    )
                    .child(div().text_sm().child(if p.silent {
                        lang.text("Сохранить без открытия", "Save without opening")
                    } else {
                        match p.pane {
                            Pane::Default => {
                                lang.text("Открыть после сохранения", "Open after saving")
                            }
                            Pane::Tab => lang.text("Открыть в новой вкладке", "Open in new tab"),
                            Pane::Split => lang.text("Открыть справа", "Open to the right"),
                            Pane::Down => lang.text("Открыть снизу", "Open below"),
                            Pane::Window => {
                                lang.text("Открыть в отдельном окне", "Open in new window")
                            }
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(button(false, lang.text("Отмена", "Cancel")))
                            .child(button(true, title)),
                    ),
            )
    }
}
