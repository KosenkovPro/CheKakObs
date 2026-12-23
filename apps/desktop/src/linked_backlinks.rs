use super::*;
use backlinks::Panel;

pub(super) struct Linked {
    pub note: EntityId,
    pub panel: Panel,
}
impl Linked {
    // Separate identity for callbacks and filters even when the same note
    // also has its document footer open.
    pub fn id(&self) -> EntityId {
        self.panel.filter.entity_id()
    }
}
impl Desk {
    pub(super) fn show_linked(&mut self, note: EntityId, w: &mut Window, cx: &mut Context<Self>) {
        if !self.workspace.backlinks || !self.tabs.iter().any(|t| t.e.entity_id() == note) {
            return;
        }
        let tab = if let Some(i) = self.linked_backlinks.iter().position(|l| l.note == note) {
            self.linked_backlinks.remove(i)
        } else {
            Linked {
                note,
                panel: Panel::new(w, cx),
            }
        };
        self.linked_backlinks.push(tab);
        cx.notify();
    }
    pub(super) fn sync_linked(&mut self) {
        self.linked_backlinks.retain(|l| {
            self.workspace.backlinks && self.tabs.iter().any(|t| t.e.entity_id() == l.note)
        });
        if let Some((_, hidden)) = self.linked_backlinks.split_last_mut() {
            for l in hidden {
                if l.panel.result.is_some() || l.panel.running() {
                    l.panel.reset()
                }
            }
        }
    }
    pub(super) fn linked_view(&self, width: f32, cx: &Context<Self>) -> Option<AnyElement> {
        let selected = self.linked_backlinks.last()?;
        let mut strip = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .py_1()
            .border_b_1()
            .border_color(self.selected());
        // Display in document order so selecting a tab doesn't move it.
        for (i, t) in self.tabs.iter().enumerate() {
            let id = t.e.entity_id();
            if !self.linked_backlinks.iter().any(|l| l.note == id) {
                continue;
            }
            let name = t.n.path.strip_suffix(".md").unwrap_or(&t.n.path);
            strip = strip.child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .rounded_md()
                    .when(id == selected.note, |d| d.bg(self.selected()))
                    .child(div().min_w_0().truncate().child(self.btn(
                        196000 + 2 * i,
                        format!("🔗 {name}"),
                        Cmd::SelectLinked(id),
                        cx,
                    )))
                    .child(self.btn(196001 + 2 * i, "×".into(), Cmd::CloseLinked(id), cx)),
            );
        }
        Some(
            div()
                .id("linked-backlinks")
                .w(px(width))
                .min_h_0()
                .flex_none()
                .border_l_1()
                .border_color(self.selected())
                .flex()
                .flex_col()
                .px_2()
                .child(
                    div()
                        .pt_2()
                        .text_color(self.accent())
                        .child("Обратные ссылки"),
                )
                .child(
                    div()
                        .id("linked-strip")
                        .max_h(px(120.))
                        .overflow_y_scroll()
                        .child(strip),
                )
                .child(
                    div()
                        .id(("linked-scroll", selected.id()))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .pt_2()
                        .child(self.mentions_view(Some(selected.id()), &selected.panel, cx)),
                )
                .into_any_element(),
        )
    }
}
