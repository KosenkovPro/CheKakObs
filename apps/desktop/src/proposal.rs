use super::*;
use vault::proposal::Proposal;

pub(super) struct Review {
    edit: Proposal,
    line: usize,
    context: String,
    focus: FocusHandle,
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
        let result = (|| -> vault::Result<Review> {
            let raw = live_table::clipboard(cx)
                .and_then(|item| item.text())
                .ok_or("Скопируйте JSON предложения")?;
            if raw.len() > 256 * 1024 {
                return Err("Слишком большой JSON предложения".into());
            }
            let edit: Proposal =
                serde_json::from_str(&raw).map_err(|_| "Скопируйте полный JSON из propose_edit")?;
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
            Ok(Review {
                edit,
                line,
                context,
                focus,
            })
        })();
        match result {
            Ok(p) => self.proposal = Some(p),
            Err(e) => self.status = e,
        }
        cx.notify();
    }
    pub(super) fn finish_proposal(&mut self, apply: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.proposal.take() else {
            return;
        };
        self.focus_document(w, cx);
        if apply {
            match self.proposal_range(&p.edit, cx) {
                Err(e) => self.status = e,
                Ok(range) => {
                    let tab = &self.tabs[self.active];
                    let start = tab.n.text[..range.start].encode_utf16().count();
                    let end = start + p.edit.before.encode_utf16().count();
                    tab.e.update(cx, |state, cx| {
                        state.set_selections(vec![(range.clone(), false)], cx);
                        state.replace_text_in_range(Some(start..end), &p.edit.after, w, cx);
                        state.set_selections(
                            vec![(range.start..range.start + p.edit.after.len(), false)],
                            cx,
                        );
                    });
                    self.status = "Замена в редакторе · Ctrl+Z для отмены".into();
                }
            }
        }
        cx.notify();
    }
    pub(super) fn proposal_view(&self, p: &Review, cx: &Context<Self>) -> impl IntoElement {
        let block = |label: &str, text: &str| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(format!("{label} · {} симв.", text.chars().count()))
                .child(
                    div()
                        .bg(self.selected())
                        .p_3()
                        .rounded_md()
                        .child(if text.is_empty() {
                            "(удаление)".to_string()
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
            .child(div().text_xl().child("Предложенная правка · MCP"))
            .child(div().id("edit-proposal").flex_1().min_h_0().overflow_y_scroll()
                .child(format!("{} · строка {} · позиция {}",p.edit.path,p.line,p.edit.offset+1))
                .child(div().text_sm().py_2().child(p.context.clone()))
                .child(block("Сейчас",&p.edit.before)).child(block("После замены",&p.edit.after)))
            .child(div().text_sm().child("Проверьте Markdown из буфера обмена. После замены действует автосохранение редактора."))
            .child(div().flex().justify_end().gap_2()
                .child(button("reject-edit","Отмена").on_click(cx.listener(|s,_,w,cx|s.finish_proposal(false,w,cx))))
                .child(button("accept-edit","Заменить в заметке").bg(self.accent()).on_click(cx.listener(|s,_,w,cx|s.finish_proposal(true,w,cx)))))
        )
    }
}
