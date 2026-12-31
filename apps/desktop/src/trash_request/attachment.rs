use super::*;
use vault::pair::AttachmentPlan;

#[derive(Clone)]
pub(crate) struct AttachmentRequest {
    pub(crate) duplicate: bool,
    pub(crate) scanning: bool,
    pub(crate) usage: Option<Arc<vault::AttachmentUsage>>,
    pub(crate) selected: usize,
    pub(crate) plan: Option<vault::Result<Arc<AttachmentPlan>>>,
}

impl AttachmentRequest {
    pub(super) fn ready(&self) -> bool {
        !self.scanning && self.plan.as_ref().is_some_and(Result::is_ok)
    }

    pub(crate) fn prompt(&self, valid: bool, lang: vault::UiLanguage) -> (String, &'static str) {
        let title = if self.duplicate {
            lang.text("Создать копию", "Duplicate")
        } else {
            lang.text("Удалить в архив", "Archive and remove")
        };
        let message = match &self.plan {
            None => lang
                .text("Проверяем вложение…", "Checking attachment…")
                .to_owned(),
            Some(Err(e)) => e.clone(),
            Some(Ok(_)) if self.scanning => lang
                .text(
                    "Ищем ссылки в сохранённых заметках и Canvas…",
                    "Finding links in saved notes and canvases…",
                )
                .into(),
            Some(Ok(_)) if !valid => lang
                .text(
                    "Закройте вложение и повторите запрос",
                    "Close the attachment and try again",
                )
                .to_owned(),
            Some(Ok(plan)) => {
                let action = if let Some(to) = plan.destination() {
                    format!("{} · {to}", lang.text("Создать копию", "Duplicate as"))
                } else {
                    lang.text("Удалить файл? Копия останется в восстановлении файлов. Ссылки не изменятся.",
                              "Remove file? A copy will remain in File recovery. Links will stay unchanged.").to_owned()
                };
                format!("{action} · {} {}", plan.bytes(), lang.text("байт", "bytes"))
            }
        };
        (message, title)
    }
}

impl TrashRequest {
    pub(crate) fn attachment(&self) -> Option<&AttachmentRequest> {
        match &self.source {
            Source::Attachment(request) => Some(request),
            _ => None,
        }
    }
}

impl Desk {
    pub(crate) fn can_review_attachment(&self, path: &str, duplicate: bool) -> bool {
        self.workspace.files_enabled
            && self.v.local_media(path).is_some()
            && vault::pair::attachment_path(path)
            && (duplicate
                || (!self.files_out.contains_key(path)
                    && !self.file_openings.contains_key(path)
                    && !self.media_out.contains_key(path)
                    && self.audio.current_path() != Some(path)
                    && self.zoom.as_deref() != Some(path)
                    && !self.has_video_path(path)
                    && !self.file_items().iter().any(|(p, _)| *p == path)))
    }

    pub(crate) fn request_attachment(
        &mut self,
        path: &str,
        duplicate: bool,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || !self.can_review_attachment(path, duplicate)
        {
            return Err("Attachment unavailable. Close open media and finish pending operations.");
        }
        let stamp = Arc::new(());
        let ticket = Arc::downgrade(&stamp);
        self.deleting = Some(TrashRequest {
            path: path.into(),
            revision: String::new(),
            stamp,
            window: None,
            source: Source::Attachment(AttachmentRequest {
                duplicate,
                scanning: false,
                usage: None,
                selected: 0,
                plan: None,
            }),
        });
        let source = path.to_owned();
        let lang = self.appearance.language;
        let v = self.v.clone();
        let cancel = ticket.clone();
        let job = cx.background_executor().spawn(async move {
            AttachmentPlan::review(&v, &source, duplicate, lang, || cancel.strong_count() == 0)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |d, cx| {
                let Some(r) = d
                    .deleting
                    .as_mut()
                    .filter(|r| ticket.ptr_eq(&Arc::downgrade(&r.stamp)))
                else {
                    return;
                };
                let Source::Attachment(media) = &mut r.source else {
                    return;
                };
                if let Ok(plan) = &result {
                    r.revision = plan.revision().to_owned();
                }
                media.plan = Some(result.map(Arc::new));
                r.stamp = Arc::new(());
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        Ok(
            serde_json::json!({"dispatched":true,"path":path,"panel":"attachment","duplicate":duplicate}),
        )
    }

    pub(crate) fn attachment_usage_action(
        &mut self,
        row: Option<usize>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(request) = self.deleting.as_ref().filter(|r| r.current(self, cx)) else {
            return false;
        };
        if !request.attachment().is_some_and(|media| !media.duplicate) {
            return false;
        }
        let r = self.deleting.as_mut().unwrap();
        let Source::Attachment(media) = &mut r.source else {
            return false;
        };
        if let Some(index) = row {
            if !media
                .usage
                .as_ref()
                .is_some_and(|report| index < report.rows.len())
            {
                return false;
            }
            media.selected = index;
            r.stamp = Arc::new(());
            cx.notify();
            return true;
        }

        media.scanning = true;
        media.selected = 0;
        media.usage = None;
        r.stamp = Arc::new(());
        let ticket = Arc::downgrade(&r.stamp);
        let cancel = ticket.clone();
        let path = r.path.clone();
        let vault = self.v.clone();
        let job = cx
            .background_executor()
            .spawn(async move { vault.attachment_usage(&path, || cancel.strong_count() == 0) });
        cx.spawn(async move |this, cx| {
            let report = job.await;
            let _ = this.update(cx, |desk, cx| {
                let Some(r) = desk
                    .deleting
                    .as_mut()
                    .filter(|r| ticket.ptr_eq(&Arc::downgrade(&r.stamp)))
                else {
                    return;
                };
                let Source::Attachment(media) = &mut r.source else {
                    return;
                };
                media.scanning = false;
                media.usage = report.map(Arc::new);
                if media.usage.is_none() {
                    media.plan = Some(Err(desk
                        .appearance
                        .language
                        .text(
                            "Вложение недоступно. Повторите запрос.",
                            "Attachment unavailable. Try again.",
                        )
                        .into()));
                }
                r.stamp = Arc::new(());
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub(crate) fn attachment_usage_panel(
        &self,
        media: &AttachmentRequest,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let mut panel = div().flex().flex_col().min_w_0().text_sm();
        let Some(report) = &media.usage else {
            return panel;
        };
        panel = panel
            .child(format!(
                "{} · {}   {} · {}   {} · {}   {} · {}",
                lang.text("Прямые ссылки", "Direct links"),
                report.direct,
                lang.text("Неоднозначные", "Ambiguous"),
                report.ambiguous,
                lang.text("Сменят цель", "Will redirect"),
                report.redirected,
                lang.text("Неполные данные", "Incomplete files"),
                report.skipped,
            ))
            .child(lang.text(
                "Снимок сохранённых заметок и Canvas. Перед удалением можно обновить.",
                "Snapshot of saved notes and canvases. Refresh before removing if needed.",
            ));
        if let Some(row) = report.rows.get(media.selected) {
            let i = media.selected;
            let path = row.path.clone();
            panel = panel
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .when(i > 0, |v| {
                            v.child(self.btn(
                                155101,
                                "←".into(),
                                Cmd::AttachmentUsage(Some(i - 1)),
                                cx,
                            ))
                        })
                        .child(format!("{}/{}", i + 1, report.rows.len()))
                        .when(i + 1 < report.rows.len(), |v| {
                            v.child(self.btn(
                                155102,
                                "→".into(),
                                Cmd::AttachmentUsage(Some(i + 1)),
                                cx,
                            ))
                        })
                        .child(
                            div()
                                .id("attachment-usage-path")
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(path.clone())
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                                }),
                        ),
                )
                .child(format!(
                    "{} {} · {} {} · {} {}{}",
                    lang.text("Прямые", "Direct"),
                    row.direct,
                    lang.text("Неоднозначные", "Ambiguous"),
                    row.ambiguous,
                    lang.text("Сменят цель", "Will redirect"),
                    row.redirected,
                    if row.skipped {
                        lang.text(" · проверено не полностью", " · incomplete")
                    } else {
                        ""
                    }
                ));
        }
        panel
    }

    pub(super) fn confirm_attachment(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(r) = self.deleting.as_ref().filter(|r| r.current(self, cx)) else {
            return false;
        };
        let Some(Ok(plan)) = r.attachment().and_then(|m| m.plan.as_ref()) else {
            return false;
        };
        let plan = plan.clone();
        let duplicate = plan.destination().is_some();
        self.submit_explorer_write(duplicate, move |v| plan.commit(v), cx)
    }

    pub(super) fn submit_explorer_write(
        &mut self,
        duplicate: bool,
        write: impl FnOnce(&mut Vault) -> vault::Result<String> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        let job = self.start_attachment_write(duplicate, write, cx);
        match job {
            Ok(job) => {
                self.deleting = None;
                self.selection = Default::default();
                job.detach();
                cx.notify();
                true
            }
            Err(e) => {
                self.status = e;
                cx.notify();
                false
            }
        }
    }
}
