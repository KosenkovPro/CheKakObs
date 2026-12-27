use super::*;

impl Desk {
    fn store_canvas_options(
        &mut self,
        next: Options,
        origin: EntityId,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.workspace.canvas {
            return Err("Модуль холста выключен".into());
        }
        if self.workspace.canvas_options != next {
            let mut workspace = self.workspace.clone();
            workspace.canvas_options = next;
            self.v.save_workspace(&self.workspace, &workspace)?;
            self.workspace = workspace;
        }
        for link in self
            .files_out
            .values()
            .filter(|l| l.view.entity_id() != origin)
        {
            link.view.update(cx, |child, cx| {
                child.workspace.canvas_options = next;
                cx.notify();
            });
        }
        cx.notify();
        Ok(())
    }
    pub(super) fn change_canvas_options(
        &mut self,
        next: Options,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let id = cx.entity_id();
        if let Some(host) = &self.file_host {
            let owner = host.canvas_owner(cx).ok_or("Основное окно закрыто")?;
            owner.update(cx, |desk, cx| {
                if !desk
                    .files_out
                    .values()
                    .any(|link| link.view.entity_id() == id)
                {
                    return Err("Окно холста изменилось".into());
                }
                desk.store_canvas_options(next, id, cx)
            })?;
            self.workspace.canvas_options = next;
            Ok(())
        } else {
            self.store_canvas_options(next, id, cx)
        }
    }
    pub(super) fn canvas_options(&self, v: &View, cx: &Context<Self>) -> Div {
        let opts = self.workspace.canvas_options;
        let mut panel = div()
            .flex()
            .flex_col()
            .p_2()
            .gap_1()
            .text_sm()
            .child(div().px_2().py_1().child("Настройки холста"))
            .child(div().px_2().text_xs().child("Для текущего хранилища"));
        for (i, (label, active)) in [
            ("Показать сетку", opts.dots),
            ("Привязка к сетке", opts.snap),
            ("Шаг 12", opts.spacing == 12),
            ("Шаг 24", opts.spacing == 24),
            ("Шаг 48", opts.spacing == 48),
            ("Привязка к объектам", opts.objects),
            ("Названия над карточками", opts.titles),
            ("Прокрутка колесом", opts.vertical_wheel),
            ("Связь из карточки по Ctrl + Drag", opts.ctrl_drag),
            ("Масштаб 100%", false),
            ("Сбросить настройки", false),
            ("Готово", false),
        ]
        .into_iter()
        .enumerate()
        {
            let bounds = v.bounds.clone();
            let tint = self.selected();
            panel = panel.child(
                div()
                    .id(("board-option", i))
                    .role(Role::Button)
                    .aria_label(label)
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(move |d| d.bg(tint))
                    .child(if i < 9 {
                        format!("{}  {label}", if active { "✓" } else { "　" })
                    } else {
                        label.to_owned()
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        let Some(v) = &mut s.board else { return };
                        if !std::rc::Rc::ptr_eq(&bounds, &v.bounds) || !v.options_open {
                            return;
                        }
                        let mut next = s.workspace.canvas_options;
                        match i {
                            0 => next.dots = !next.dots,
                            1 => next.snap = !next.snap,
                            2..=4 => next.spacing = [12, 24, 48][i - 2],
                            5 => next.objects = !next.objects,
                            6 => next.titles = !next.titles,
                            7 => next.vertical_wheel = !next.vertical_wheel,
                            8 => next.ctrl_drag = !next.ctrl_drag,
                            9 => {
                                v.magnify(1. / v.scale(), Default::default());
                                v.options_open = false;
                                s.status = format!("Масштаб холста · {:.1}%", v.scale() * 100.);
                            }
                            10 => next = Options::default(),
                            _ => v.options_open = false,
                        }
                        if next != s.workspace.canvas_options
                            && let Err(error) = s.change_canvas_options(next, cx)
                        {
                            s.status = error;
                        }
                        s.view_focus.focus(w, cx);
                        cx.notify();
                    })),
            );
            if i == 7 {
                panel = panel.child(div().px_2().text_xs().child(if opts.vertical_wheel {
                    "Ctrl + колесо меняет масштаб"
                } else {
                    "Ctrl + колесо прокручивает холст"
                }));
            }
        }
        div()
            .absolute()
            .top(px(50.))
            .right_2()
            .max_w_full()
            .occlude()
            .bg(self.panel())
            .rounded_lg()
            .shadow_lg()
            .child(
                panel
                    .id("canvas-options-list")
                    .max_h((v.bounds.get().size.height - px(58.)).max(px(64.)))
                    .overflow_y_scroll(),
            )
    }
}
