use super::*;
use backlinks::Panel;
mod agent;
mod resize;
pub(super) use resize::Dock;

#[derive(Clone)]
struct DragLinked {
    panel: EntityId,
    source: Option<usize>,
    title: String,
}
impl Render for DragLinked {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.title.clone())
    }
}

pub(super) struct Linked {
    pub note: EntityId,
    pub slot: Option<usize>,
    pub anchor: Option<EntityId>,
    pub panel: Panel,
    pub sizes: vault::LinkedSizes,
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
        if !self.workspace.backlinks || self.link_source(note).is_none() {
            return;
        }
        let tab = if let Some(i) = self.linked_backlinks.iter().position(|l| l.note == note) {
            self.linked_backlinks.remove(i)
        } else {
            Linked {
                note,
                slot: None,
                anchor: None,
                panel: Panel::new(w, cx, self.appearance.language),
                sizes: Default::default(),
            }
        };
        self.reveal_linked_dock(&tab);
        self.linked_backlinks.push(tab);
        cx.notify();
    }
    pub(super) fn sync_linked(&mut self) {
        self.linked_backlinks.retain(|l| {
            self.workspace.backlinks
                && (self.tabs.iter().any(|t| t.e.entity_id() == l.note)
                    || self.linked_sources.contains_key(&l.note))
        });
        let count = self.linked_slot_count();
        for l in &mut self.linked_backlinks {
            if l.anchor.is_some_and(|id| {
                !self
                    .tabs
                    .iter()
                    .any(|t| t.e.entity_id() == id && (t.popout.is_some() || t.opening))
            }) {
                l.anchor = None;
            }
            if l.slot.is_some_and(|s| s >= count) {
                l.slot = None;
            }
        }
        let visible = self.visible_linked();
        for l in &mut self.linked_backlinks {
            if !visible.contains(&l.id()) && (l.panel.result.is_some() || l.panel.running()) {
                l.panel.reset();
            }
        }
    }
    pub(super) fn linked_slot_count(&self) -> usize {
        if self.split.is_some() {
            self.grid.branches.len() + 2
        } else {
            0
        }
    }
    fn linked_dock(&self, l: &Linked) -> Option<usize> {
        l.slot
            .filter(|&s| s < self.linked_slot_count() && self.web.active.is_none())
    }
    pub(super) fn linked_selected(&self, slot: Option<usize>) -> Option<&Linked> {
        self.linked_backlinks
            .iter()
            .rev()
            .find(|l| self.linked_window(l).is_none() && self.linked_dock(l) == slot)
    }
    // A group keeps its selected panel even when another group fills
    // the editor. Explicitly opening that panel must reveal its dock.
    pub(super) fn reveal_linked_dock(&mut self, tab: &Linked) {
        if let Some(active) = self.maximized_slot()
            && self.linked_window(tab).is_none()
            && self.linked_dock(tab).is_some_and(|slot| slot != active)
        {
            self.grid.maximized = false;
        }
    }

    pub(super) fn visible_linked(&self) -> Vec<EntityId> {
        let active = self.maximized_slot();
        let mut seen = std::collections::HashSet::new();
        self.linked_backlinks
            .iter()
            .rev()
            .filter(|l| {
                let window = self.linked_window(l);
                let slot = self.linked_dock(l);
                if window.is_none() && active.zip(slot).is_some_and(|(a, s)| a != s) {
                    return false;
                }
                seen.insert((window, slot))
            })
            .map(Linked::id)
            .collect()
    }
    pub(super) fn with_linked_slot(&self, pane: Div, slot: usize, cx: &Context<Self>) -> Div {
        let accent = self.accent();
        let pane = pane
            .drag_over::<DragLinked>(move |d, _, _, _| d.border_b_4().border_color(accent))
            .on_drop(cx.listener(move |s, drag: &DragLinked, w, cx| {
                cx.stop_propagation();
                if let Some(l) = s
                    .linked_backlinks
                    .iter()
                    .find(|l| l.id() == drag.panel && l.slot == drag.source)
                {
                    s.action(Cmd::DockLinked(l.note, Some(slot)), w, cx);
                }
            }));
        let Some(view) = self.linked_view(Some(slot), 0., cx) else {
            return pane;
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(pane)
            .child(view)
    }
    pub(super) fn linked_view(
        &self,
        slot: Option<usize>,
        width: f32,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.appearance.language;
        let selected = self.linked_selected(slot)?;
        let mut header = div().flex().flex_wrap().items_center().text_xs().child(
            div()
                .text_color(self.accent())
                .child(lang.text("Обратные ссылки", "Backlinks")),
        );
        if self.linked_slot_count() > 0 && self.web.active.is_none() {
            if slot.is_some() {
                header = header.child(self.btn(
                    197800,
                    lang.text("Справа", "Right sidebar").into(),
                    Cmd::DockLinked(selected.note, None),
                    cx,
                ));
            }
            for (position, i) in self.linked_group_order().into_iter().enumerate() {
                let name = format!("{} {}", lang.text("Группа", "Group"), position + 1);
                header = if slot == Some(i) {
                    header.child(div().px_2().text_color(self.accent()).child(name))
                } else {
                    header.child(self.btn(
                        197801 + i,
                        name,
                        Cmd::DockLinked(selected.note, Some(i)),
                        cx,
                    ))
                };
            }
        }
        for (i, &h) in self.popouts.iter().enumerate() {
            if let Some(t) = self.window_tab(h) {
                header = header.child(self.btn(
                    198800 + i,
                    format!("{} · {}", lang.text("В окно", "Move to window"), t.n.path),
                    Cmd::WindowLinked(selected.note, t.e.entity_id()),
                    cx,
                ));
            }
        }
        let mut strip = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .py_1()
            .border_b_1()
            .border_color(self.selected());
        // Display in document order so selecting a tab doesn't move it.
        for (i, t) in self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .enumerate()
        {
            let id = t.e.entity_id();
            let Some(linked) = self.linked_backlinks.iter().find(|l| {
                l.note == id && self.linked_window(l).is_none() && self.linked_dock(l) == slot
            }) else {
                continue;
            };
            let name = t.n.path.strip_suffix(".md").unwrap_or(&t.n.path);
            let drag = DragLinked {
                panel: linked.id(),
                source: linked.slot,
                title: format!("🔗 {name}"),
            };
            strip = strip.child(
                div()
                    .id(("linked-tab", linked.id()))
                    .when(
                        self.linked_slot_count() > 0 && self.web.active.is_none(),
                        |d| d.on_drag(drag, |item, _, _, cx| cx.new(|_| item.clone())),
                    )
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
        let dock = slot.map_or(Dock::Right, Dock::Group);
        Some(
            div()
                .id(("linked-backlinks", selected.id()))
                .relative()
                .when(slot.is_some(), |d| {
                    d.h(relative(
                        selected.sizes.group_height.unwrap_or(420) as f32 / 1000.,
                    ))
                    .w_full()
                    .border_t_1()
                })
                .when(slot.is_none(), |d| d.w(px(width)).border_l_1())
                .min_h_0()
                .overflow_hidden()
                .flex_none()
                .border_color(self.selected())
                .flex()
                .flex_col()
                .px_2()
                .child(
                    div()
                        .id(("linked-scroll", selected.id()))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&selected.panel.scroll)
                        .pt_2()
                        .child(header)
                        .child(strip)
                        .child(self.mentions_view(Some(selected.id()), &selected.panel, cx)),
                )
                .child(self.linked_divider(selected, dock, cx))
                .into_any_element(),
        )
    }
}
