use super::*;

impl Graph {
    // The local anchor, pinned coordinates and viewport belong to navigation.
    // They can change independently while an undo is available.
    pub(super) fn custom_settings(&self, cx: &App) -> bool {
        let defaults = Desk::initial_graph(None, false);
        let d = &defaults.options;
        let o = &self.options;
        !self.inputs.is_empty()
            || !self.query.read(cx).value().is_empty()
            || o.tags != d.tags
            || o.attachments != d.attachments
            || o.existing_only != d.existing_only
            || o.orphans != d.orphans
            || o.incoming != d.incoming
            || o.outgoing != d.outgoing
            || o.neighbor_links != d.neighbor_links
            || o.depth != d.depth
            || self.arrows != defaults.arrows
            || self.highlight != defaults.highlight
            || self.parameters()
                != [
                    defaults.radius,
                    defaults.thickness,
                    defaults.fade,
                    d.center,
                    d.repel,
                    d.strength,
                    d.distance,
                ]
    }

    pub(super) fn can_restore_settings(&self, undo: bool, cx: &App) -> bool {
        !self.busy(cx)
            && self.pending.is_none()
            && !cx.has_active_drag()
            && if undo {
                self.before_reset.is_some() && !self.custom_settings(cx)
            } else {
                self.custom_settings(cx)
            }
    }
}

impl Desk {
    pub(super) fn restore_graph_settings(
        &mut self,
        undo: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.mcp_dialog_open() {
            return false;
        }
        let Some(g) = self.graph.as_mut() else {
            return false;
        };
        if !g.can_restore_settings(undo, cx) {
            return false;
        }

        let next = if undo {
            *g.before_reset.take().unwrap()
        } else {
            let mut previous = g.state(false, cx);
            previous.options.pins.clear();
            previous.options.local = None;
            g.before_reset = Some(Box::new(previous));
            Self::initial_graph(None, false)
        };
        self.install_graph_settings(next, w, cx)
    }

    pub(super) fn install_graph_settings(
        &mut self,
        mut next: vault::GraphState,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(g) = self.graph.as_mut() else {
            return false;
        };
        g.import = None;
        next.options.local = g.options.local.take();
        next.options.pins = std::mem::take(&mut g.options.pins);
        let group_focused = g
            .inputs
            .iter()
            .any(|row| row.input.read(cx).focus_handle(cx).is_focused(w));
        g.sliders = sliders::Sliders::new(&next, cx);
        g.query.update(cx, |field, cx| {
            field.set_value(next.options.query.clone(), w, cx)
        });
        g.inputs = next
            .groups
            .into_iter()
            .map(|group| GroupInput::new(group, self.appearance.language, w, cx))
            .collect();
        g.group_scroll.set_offset(Point::default());
        g.options = next.options;
        g.arrows = next.arrows;
        g.highlight = next.highlight;
        g.radius = next.radius;
        g.thickness = next.thickness;
        g.fade = next.fade;
        if group_focused {
            self.view_focus.focus(w, cx);
        }
        self.build_graph(false, cx);
        true
    }

    pub(super) fn graph_defaults_button(&self, g: &Graph, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let owner = g.query.entity_id();
        let undo = g.before_reset.is_some() && !g.custom_settings(cx);
        let enabled = g.can_restore_settings(undo, cx);
        let label = if undo {
            lang.text("Отменить сброс настроек графа", "Undo graph settings reset")
        } else {
            lang.text(
                "Восстановить настройки графа по умолчанию",
                "Restore default graph settings",
            )
        };
        let hover = self.chrome_hover();
        div()
            .id(("graph-defaults", owner))
            .role(Role::Button)
            .aria_label(label)
            .size(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .when(!enabled, |b| b.opacity(0.45))
            .when(enabled, |b| b.cursor_pointer().hover(move |d| d.bg(hover)))
            .child(self.glyph(if undo { Icon::Reopen } else { Icon::Refresh }, 16.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
            .on_click(cx.listener(move |s, _, w, cx| {
                if enabled && s.graph_active(owner) && s.right_panel_open() {
                    s.restore_graph_settings(undo, w, cx);
                }
            }))
    }
}
