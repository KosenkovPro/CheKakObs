use super::*;
use gpui_component::tooltip::Tooltip;

impl Preferences {
    pub(super) fn reset_details(
        &self,
        row: usize,
        target: hotkeys::Binding,
        plan: hotkeys::ResetReview,
        background: Rgba,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.language;
        let mut details = div()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .py_2()
            .text_xs()
            .child(lang.text(
                "Занятые сочетания по умолчанию",
                "Default hotkeys already in use",
            ));
        for label in plan.labels() {
            details = details.child(label);
        }
        if !plan.can_reassign {
            return details.child(lang.text(
                "Сначала освободите сочетания в раскладке или недоступном пакете.",
                "First release the hotkeys in the workspace or unavailable package.",
            ));
        }
        let label = lang.text("Переназначить и сбросить", "Reassign and reset");
        details.child(lang.text(
            "Эти команды потеряют указанные сочетания. Текущие сочетания выбранной команды заменятся стандартными.",
            "These commands will lose the listed hotkeys. The selected command’s current bindings will be replaced by its defaults.",
        )).child(div().id(("confirm-key-reset", row)).role(Role::Button).tab_index(0)
            .aria_label(label).cursor_pointer().focus_visible(|d| d.underline())
            .rounded_md().bg(background).px_2().py_1().child(label)
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.reset_review.as_ref() != Some(&plan.token) {
                    return;
                }
                s.reset_review = None;
                if let Some(desk) = s.desk.upgrade() {
                    let result = desk.update(cx, |d, cx| d.reassign_defaults(&target, &plan.token, cx));
                    s.error = result.err().unwrap_or_default();
                }
                cx.notify();
            })))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn hotkey_chip(
        &self,
        row: usize,
        column: usize,
        binding: &hotkeys::Binding,
        title: &str,
        key: &str,
        conflict: bool,
        editable: bool,
        background: Rgba,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.language;
        let display = hotkeys::display_chord(key);
        let filter = key.to_owned();
        let remove = key.to_owned();
        let target = binding.clone();
        let hint = if conflict {
            lang.text(
                "Конфликт · Показать все назначения",
                "Conflict · Show all assignments",
            )
        } else {
            lang.text("Фильтровать по сочетанию", "Filter by hotkey")
        };
        let tooltip = format!("{hint} · {display}");
        let delete = lang.text("Удалить сочетание", "Remove hotkey");
        div()
            .flex()
            .items_center()
            .max_w_full()
            .min_w_0()
            .rounded_md()
            .bg(background)
            .border_1()
            .border_color(background)
            .when(conflict, |d| d.border_color(rgb(0xdf647b)))
            .child(
                div()
                    .id(SharedString::from(format!("filter-binding-{row}-{column}")))
                    .tab_index(0)
                    .role(Role::Button)
                    .aria_label(format!("{hint} · {display} · {title}"))
                    .tooltip(move |w, cx| Tooltip::new(tooltip.clone()).build(w, cx))
                    .focus_visible(|d| d.underline())
                    .hover(|d| d.underline())
                    .cursor_pointer()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .pl_2()
                    .pr_1()
                    .py_1()
                    .child(if conflict {
                        format!("!  {display}")
                    } else {
                        display.clone()
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.select_page(5, w, cx);
                        s.filter_shortcuts(0, Some(filter.clone()), cx);
                    })),
            )
            .when(editable, |chip| {
                chip.child(
                    div()
                        .id(SharedString::from(format!("binding-{row}-{column}")))
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label(format!("{delete} · {display} · {title}"))
                        .tooltip(move |w, cx| Tooltip::new(delete).build(w, cx))
                        .focus_visible(|d| d.underline())
                        .cursor_pointer()
                        .flex_none()
                        .px_1()
                        .py_1()
                        .rounded_md()
                        .hover(|d| d.bg(rgba(0xdf647b33)))
                        .child("×")
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.capture = None;
                            s.update_keys(
                                target.clone(),
                                hotkeys::Change::Remove(remove.clone()),
                                cx,
                            );
                        })),
                )
            })
    }
}
