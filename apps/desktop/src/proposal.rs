use super::*;
use vault::proposal::Proposal;

pub(super) enum Review {
    Edit(Box<EditReview>),
    Uri(Box<crate::launch::UriReview>),
}

pub(super) struct EditReview {
    owner: EntityId,
    direct: bool,
    token: String,
    edit: Proposal,
    line: usize,
    context: String,
    focus: FocusHandle,
}

impl EditReview {
    pub(super) fn direct(&self) -> bool {
        self.direct
    }
}

impl Desk {
    fn proposal_range(&self, edit: &Proposal, cx: &App) -> vault::Result<std::ops::Range<usize>> {
        let tab = self
            .tabs
            .get(self.active)
            .ok_or("Откройте заметку для редактирования")?;
        let state = tab.e.read(cx);
        if self.special_view()
            || self.preview()
            || self.graph.is_some()
            || self.review.is_some()
            || tab.opening
            || tab.popout.is_some()
            || tab.conflict.is_some()
            || tab.draft.is_some()
            || state.is_composing()
            || !state.is_editable()
            || state.value().as_ref() != tab.n.text
            || self.v.changed(&tab.n.path, &tab.n.rev)
        {
            return Err("Сохраните заметку и проверьте её версию перед заменой".into());
        }
        edit.range(&tab.n.path, &tab.n.rev, &tab.n.text)
    }
    pub(super) fn review_proposal(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let result = (|| -> vault::Result<EditReview> {
            let raw = live_table::clipboard(cx)
                .and_then(|item| item.text())
                .ok_or("Скопируйте JSON предложения")?;
            if raw.len() > 256 * 1024 {
                return Err("Слишком большой JSON предложения".into());
            }
            let edit: Proposal =
                serde_json::from_str(&raw).map_err(|_| "Скопируйте полный JSON из propose_edit")?;
            self.prepare_review(edit, false, w, cx)
        })();
        match result {
            Ok(p) => self.proposal = Some(Review::Edit(Box::new(p))),
            Err(e) => self.status = e,
        }
        cx.notify();
    }
    fn prepare_review(
        &self,
        edit: Proposal,
        direct: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<EditReview> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let token = crate::mcp_session::digest_hex(&format!("{}:{now}:{seq}", std::process::id()));
        let range = self.proposal_range(&edit, cx)?;
        let line = self.tabs[self.active].n.text[..range.start]
            .bytes()
            .filter(|b| *b == b'\n')
            .count()
            + 1;
        let focus = cx.focus_handle();
        let text = &self.tabs[self.active].n.text;
        let prefix = text[..range.start]
            .chars()
            .rev()
            .take(80)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        let suffix = text[range.end..].chars().take(80).collect::<String>();
        let context = format!("{prefix} ⟦…⟧ {suffix}");
        focus.focus(w, cx);
        Ok(EditReview {
            owner: self.tabs[self.active].e.entity_id(),
            direct,
            token,
            edit,
            line,
            context,
            focus,
        })
    }

    fn review_range(&self, review: &EditReview, cx: &App) -> vault::Result<std::ops::Range<usize>> {
        if self
            .tabs
            .get(self.active)
            .is_none_or(|t| t.e.entity_id() != review.owner)
        {
            return Err("Исходная вкладка изменилась. Откройте предложение заново".into());
        }
        self.proposal_range(&review.edit, cx)
    }

    pub(super) fn mcp_proposal(
        &mut self,
        name: &str,
        args: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use serde_json::json;
        if name == "desktop_propose_edit" {
            if self.mcp_dialog_open()
                || self.jump_busy(cx)
                || self.pending_save.is_some()
                || cx.has_active_drag()
            {
                return Err("Finish the current operation before opening a proposal");
            }
            let mut fields = args.clone();
            if fields.get("format").is_none() {
                fields["format"] = json!(Proposal::FORMAT);
            }
            let edit: Proposal =
                serde_json::from_value(fields).map_err(|_| "Invalid edit proposal")?;
            let review=self.prepare_review(edit,true,w,cx)
                .map_err(|_|"Open the saved source in the main editor and verify the revision, offset and exact Markdown body fragment")?;
            let result = json!({"path":review.edit.path,"token":review.token,"line":review.line,"pending":true,"written":false,"manualApproval":true});
            self.proposal = Some(Review::Edit(Box::new(review)));
            cx.notify();
            return Ok(result);
        }
        let Some(Review::Edit(review)) = &self.proposal else {
            return Err("No pending Markdown proposal");
        };
        if args.get("token").is_some_and(|t| t != &review.token) {
            return Err("The proposal has changed");
        }
        if name == "desktop_dismiss_proposal" {
            if !review.direct || args["token"] != review.token || args["path"] != review.edit.path {
                return Err("Only the exact desktop proposal can be dismissed");
            }
            self.finish_proposal(false, w, cx);
            return Ok(json!({"dismissed":true,"written":false}));
        }
        Ok(
            json!({"token":review.token,"source":if review.direct{"desktop"}else{"clipboard"},
            "proposal":review.edit,"line":review.line,"context":review.context,"manualApproval":true,
            "canDismiss":review.direct,"current":self.review_range(review,cx).is_ok()}),
        )
    }

    pub(super) fn finish_proposal(&mut self, apply: bool, w: &mut Window, cx: &mut Context<Self>) {
        if apply && matches!(self.proposal, Some(Review::Uri(_))) {
            return;
        }
        let Some(p) = self.proposal.take() else {
            return;
        };
        self.focus_document(w, cx);
        let Review::Edit(p) = p else {
            if let Review::Uri(review) = p
                && let Some(source) = review.origin
            {
                source.restore_focus(self, cx);
            }
            cx.notify();
            return;
        };
        if apply {
            match self.review_range(&p, cx) {
                Err(e) => self.status = e,
                Ok(range) => {
                    let tab = &self.tabs[self.active];
                    let inserted = range.start..range.start + p.edit.after.len();
                    if !tab.e.update(cx, |state, cx| {
                        if !state.replace_exact_edit(range, p.edit.after, w, cx) {
                            return false;
                        }
                        state.set_selections(vec![(inserted, false)], cx);
                        true
                    }) {
                        self.status = "Редактор отклонил замену".into();
                        cx.notify();
                        return;
                    }
                    self.status = crate::hotkeys::display_chord(self.appearance.language.text(
                        "Замена в редакторе · Ctrl+Z для отмены",
                        "Text replaced in editor · Ctrl+Z to undo",
                    ));
                }
            }
        }
        cx.notify();
    }
    pub(super) fn proposal_view(&self, p: &Review, cx: &Context<Self>) -> AnyElement {
        match p {
            Review::Edit(p) => self.edit_review_view(p, cx).into_any_element(),
            Review::Uri(p) => self.uri_review_view(p, cx).into_any_element(),
        }
    }

    fn edit_review_view(&self, p: &EditReview, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let finish = |apply: bool| {
            let token = p.token.clone();
            cx.listener(move |desk, _: &ClickEvent, w, cx| {
                if matches!(&desk.proposal, Some(Review::Edit(edit)) if edit.token == token) {
                    desk.finish_proposal(apply, w, cx);
                }
            })
        };
        let block = |label: &str, text: &str| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(format!(
                    "{label} · {} {}",
                    text.chars().count(),
                    lang.text("симв.", "characters")
                ))
                .child(
                    div()
                        .bg(self.selected())
                        .p_3()
                        .rounded_md()
                        .child(if text.is_empty() {
                            lang.text("(удаление)", "(deletion)").to_string()
                        } else {
                            text.replace('\t', "⇥   ").replace('\n', "↵\n")
                        }),
                )
        };
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_md()
                .bg(self.selected())
                .cursor_pointer()
                .hover(|b| b.bg(self.accent()))
                .child(label)
        };
        div().absolute().inset_0().occlude().track_focus(&p.focus).bg(rgba(0x00000077)).flex().items_center().justify_center().p_4().child(
            div().flex().flex_col().gap_3().p_5().rounded_lg().shadow_lg().bg(self.panel()).w_full().h_full().max_w(px(740.)).max_h(px(680.))
            .child(div().text_xl().child(lang.text("Предложенная правка · MCP","Proposed edit · MCP")))
            .child(div().id("edit-proposal").flex_1().min_h_0().overflow_y_scroll()
                .child(format!("{} · {} {} · {} {}",p.edit.path,lang.text("строка","line"),p.line,lang.text("позиция","position"),p.edit.offset+1))
                .child(div().text_sm().py_2().child(p.context.clone()))
                .child(block(lang.text("Сейчас","Before"),&p.edit.before)).child(block(lang.text("После замены","After"),&p.edit.after)))
            .child(div().text_sm().child(if p.direct {
                lang.text("Предложение от клиента MCP. Проверьте Markdown перед заменой. В редакторе действует автосохранение.","Proposed by an MCP client. Review the Markdown before replacing. The editor uses autosave.")
            } else {
                lang.text("Проверьте Markdown из буфера обмена. После замены действует автосохранение редактора.","Review the Markdown from the clipboard before replacing. The editor uses autosave.")
            }))
            .child(div().flex().justify_end().gap_2()
                .child(button("reject-edit",lang.text("Отмена","Cancel")).on_click(finish(false)))
                .child(button("accept-edit",lang.text("Заменить в заметке","Replace in note")).bg(self.accent()).on_click(finish(true))))
        )
    }
}
