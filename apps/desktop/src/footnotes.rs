use super::*;
use gpui_component::input::Rope;

#[derive(Default)]
pub(super) struct List {
    source: Option<Rope>,
    notes: Vec<vault::Footnote>,
}
impl Desk {
    pub(super) fn toggle_footnotes(&mut self, cx: &mut Context<Self>) {
        if !self.workspace.footnotes {
            return;
        }
        let show = !self.footnote_panel || !self.right || self.graph.is_some();
        self.leave_graph();
        self.tags = None;
        self.outline_panel = None;
        self.drafts = None;
        self.trash = None;
        self.history = None;
        self.footnote_panel = show;
        self.right = true;
        cx.notify();
    }
    pub(super) fn edit_footnote(
        &mut self,
        id: EntityId,
        source: &Rope,
        body: std::ops::Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tabs.get_mut(self.active) else {
            return;
        };
        if !self.workspace.footnotes
            || t.e.entity_id() != id
            || t.conflict.is_some()
            || t.e.read(cx).is_composing()
            || !ropey::extra::esoterica::ropes_are_instances(source, t.e.read(cx).text())
            || t.popout.is_some()
        {
            self.status = "Проверьте вкладку и изменения перед правкой сноски".into();
            cx.notify();
            return;
        }
        t.reading = false;
        t.e.update(cx, |e, cx| {
            e.set_selected_range(body, cx);
            e.focus(w, cx)
        });
        cx.notify();
    }
    pub(super) fn footnote_view(&self, t: &Tab, cx: &Context<Self>) -> impl IntoElement {
        let id = t.e.entity_id();
        let source = t.e.read(cx).text();
        let mut list = self.footnote_list.borrow_mut();
        if !list
            .source
            .as_ref()
            .is_some_and(|s| ropey::extra::esoterica::ropes_are_instances(s, source))
        {
            list.notes = vault::footnotes(&source.to_string());
            list.source = Some(source.clone());
        }
        let mut panel = div().flex().flex_col().gap_2().child(self.btn(
            156000,
            format!("Сноски · {}   ×", list.notes.len()),
            Cmd::Footnotes,
            cx,
        ));
        if list.notes.is_empty() {
            panel = panel.child("В этой заметке нет сносок")
        }
        for (i, n) in list.notes.iter().enumerate() {
            let body = n.body.clone();
            let text = source
                .slice(body.clone())
                .chars()
                .take(500)
                .collect::<String>();
            let src = source.clone();
            let hover = self.selected();
            let mut item = div().border_b_1().border_color(hover).pb_2().child(
                div()
                    .id(("edit-footnote", i))
                    .p_2()
                    .cursor_pointer()
                    .rounded_md()
                    .hover(move |d| d.bg(hover))
                    .child(format!("{}. {}", i + 1, text))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.edit_footnote(id, &src, body.clone(), w, cx)
                    })),
            );
            let mut links = div().flex().flex_wrap().gap_1().text_color(self.accent());
            for (j, (row, _)) in n.uses.iter().enumerate() {
                let row = *row;
                links = links.child(
                    div()
                        .id((SharedString::from(format!("use-{i}")), j))
                        .cursor_pointer()
                        .px_1()
                        .child(format!("↩ {}", row + 1))
                        .on_click(cx.listener(move |s, _, w, cx| s.jump_in_mode(row, w, cx))),
                );
            }
            item = item.child(links);
            panel = panel.child(item);
        }
        panel
    }
    pub(super) fn follow_footnote(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.page.iter().position(
            |l| matches!(l.spans.first(),Some((_,vault::Inline::Return(n,_))) if *n==index),
        ) {
            self.tabs[self.active]
                .reading_scroll
                .scroll_to_top_of_item(i);
            self.view_focus.focus(w, cx);
            cx.notify();
        }
    }
}
