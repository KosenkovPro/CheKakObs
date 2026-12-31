use super::*;
use gpui_component::Disableable;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) struct DraftNotice {
    request: Arc<()>,
    token: String,
    result: Option<vault::Result<vault::DraftReport>>,
}

impl Desk {
    pub(crate) fn scan_startup_drafts(&mut self, cx: &mut Context<Self>) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let request = Arc::new(());
        let ticket = Arc::downgrade(&request);
        let cancel = ticket.clone();
        let token = crate::mcp_session::digest_hex(&format!(
            "startup-drafts/{}/{:?}/{:?}/{}",
            std::process::id(),
            std::time::SystemTime::now(),
            cx.entity_id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        self.draft_notice = Some(DraftNotice {
            request,
            token,
            result: None,
        });
        let v = self.v.clone();
        let task = cx
            .background_executor()
            .spawn(async move { v.startup_drafts(|| cancel.strong_count() == 0) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |d, cx| {
                let Some(notice) = d
                    .draft_notice
                    .as_mut()
                    .filter(|n| ticket.ptr_eq(&Arc::downgrade(&n.request)))
                else {
                    return;
                };
                if result
                    .as_ref()
                    .is_ok_and(|r| r.attention() == 0 && r.skipped == 0 && r.staging_folders == 0)
                {
                    d.draft_notice = None;
                } else {
                    notice.result = Some(result);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn draft_notice_state(&self, cx: &App) -> Value {
        let Some(notice) = &self.draft_notice else {
            return Value::Null;
        };
        let Some(result) = &notice.result else {
            return json!({"pending":true});
        };
        let report = result.as_ref().ok();
        json!({
            "pending":false,"token":notice.token,"failed":result.is_err(),
            "attention":report.map(vault::DraftReport::attention),
            "stagingFolders":report.map(|r|r.staging_folders),
            "interrupted":report.map(|r|r.interrupted),
            "different":report.map(|r|r.different),"notIndexed":report.map(|r|r.not_indexed),
            "unavailable":report.map(|r|r.unavailable),"skipped":report.map(|r|r.skipped),
            "available":self.notice_available(cx)
        })
    }

    fn notice_available(&self, cx: &App) -> bool {
        !self.mcp_dialog_open() && !self.jump_busy(cx) && !cx.has_active_drag()
    }

    pub(crate) fn handle_draft_notice(
        &mut self,
        token: &str,
        open: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(notice) = self.draft_notice.as_ref().filter(|n| n.token == token) else {
            return false;
        };
        let Some(result) = &notice.result else {
            return false;
        };
        if !self.notice_available(cx) {
            return false;
        }
        let review = result.as_ref().is_ok_and(|r| r.attention() > 0);
        if open {
            self.action(Cmd::Drafts, w, cx);
            let Some(list) = self.drafts.as_mut() else {
                return false;
            };
            list.review_only = review;
        } else {
            self.draft_notice = None;
        }
        cx.notify();
        true
    }

    pub(crate) fn draft_notice_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let notice = self.draft_notice.as_ref()?;
        let result = notice.result.as_ref()?;
        if self.review.is_some() || self.drafts.is_some() {
            return None;
        }
        let lang = self.appearance.language;
        let message = match result {
            Err(_) => lang
                .text("Не удалось проверить черновики", "Could not check drafts")
                .to_owned(),
            Ok(report) => {
                let mut summary = format!(
                    "{} · {}",
                    lang.text("Черновики для проверки", "Drafts to review"),
                    report.attention()
                );
                if report.interrupted > 0 {
                    summary.push_str(&format!(
                        "    {} · {}",
                        lang.text("Из них прерванных записей", "Including interrupted drafts"),
                        report.interrupted
                    ));
                }
                if report.staging_folders > 0 {
                    let folders = format!(
                        "{} · {}",
                        lang.text("Временные папки для проверки", "Staging folders to review"),
                        report.staging_folders
                    );
                    if report.attention() == 0 {
                        summary = folders;
                    } else {
                        summary.push_str("    ");
                        summary.push_str(&folders);
                    }
                }
                if report.skipped > 0 {
                    summary.push_str(&format!(
                        "    {} · {}",
                        lang.text("Не проверено", "Unchecked"),
                        report.skipped
                    ));
                }
                summary
            }
        };
        let button = |id: &'static str, label: &'static str, open: bool| {
            let token = notice.token.clone();
            gpui_component::button::Button::new(id)
                .label(label)
                .disabled(!self.notice_available(cx))
                .on_click(cx.listener(move |d, _, w, cx| {
                    d.handle_draft_notice(&token, open, w, cx);
                }))
        };
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .bg(self.panel())
                .text_sm()
                .child(div().min_w_0().flex_1().truncate().child(message))
                .child(button(
                    "draft-notice-open",
                    lang.text("Проверить", "Review"),
                    true,
                ))
                .child(button(
                    "draft-notice-hide",
                    lang.text("Скрыть", "Dismiss"),
                    false,
                ))
                .into_any_element(),
        )
    }
}
