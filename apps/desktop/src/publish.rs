use super::*;
use vault::publish::{Edition, Plan};
pub(super) struct Panel {
    token: Arc<()>,
    pub input: Entity<InputState>,
    _subscription: Subscription,
    pub plan: Option<Arc<Plan>>,
    pub edition: Option<Edition>,
    pub busy: bool,
    folders: bool,
    pub error: String,
    offset: usize,
}
impl Desk {
    pub(super) fn begin_publish(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&Cmd::Publish) || !self.sync(w, cx) {
            return;
        }
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Поиск по пути или состоянию"));
        let subscription = cx.observe(&input, |s, _, cx| {
            if let Some(p) = &mut s.publish {
                p.offset = 0
            }
            cx.notify()
        });
        let token = Arc::new(());
        self.publish = Some(Panel {
            input: input.clone(),
            _subscription: subscription,
            token: token.clone(),
            plan: None,
            edition: None,
            busy: true,
            folders: false,
            error: String::new(),
            offset: 0,
        });
        input.update(cx, |q, cx| q.focus(w, cx));
        let v = self.v.clone();
        let task = cx
            .background_executor()
            .spawn(async move { v.publication() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.publish
                    && Arc::ptr_eq(&p.token, &token)
                {
                    p.busy = false;
                    match result {
                        Ok(plan) => p.plan = Some(Arc::new(plan)),
                        Err(e) => p.error = e,
                    }
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }
    pub(super) fn close_publish(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.publish = None;
        self.focus_document(w, cx);
        cx.notify()
    }
    pub(super) fn review_publish(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.publish else { return };
        if p.busy {
            return;
        }
        let Some(plan) = p.plan.clone() else { return };
        p.busy = true;
        p.error.clear();
        let token = p.token.clone();
        let v = self.v.clone();
        let task = cx
            .background_executor()
            .spawn(async move { plan.review(&v) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.publish
                    && Arc::ptr_eq(&p.token, &token)
                {
                    p.busy = false;
                    match result {
                        Ok(edition) => p.edition = Some(edition),
                        Err(e) => p.error = e,
                    }
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }
    pub(super) fn save_publish(
        &mut self,
        file: &std::path::Path,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &mut self.publish else { return };
        let (Some(plan), Some(edition)) = (&p.plan, &p.edition) else {
            return;
        };
        match plan.export(&self.v, edition, file) {
            Ok(()) => {
                self.status = format!("Сайт сохранён · {}", file.display());
                self.close_publish(w, cx)
            }
            Err(e) => {
                p.error = e;
                cx.notify()
            }
        }
    }
    pub(super) fn publish_view(&self, p: &Panel, cx: &Context<Self>) -> impl IntoElement {
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .bg(self.selected())
                .hover(|b| b.bg(self.accent()))
                .child(label)
        };
        let mut actions = div().flex().gap_2().items_center();
        let mut body = div()
            .id(if p.edition.is_some() {
                "site-review"
            } else {
                "site-files"
            })
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut header = div().flex().flex_col().gap_2();
        if p.busy {
            body = body.child("Проверяем файлы…")
        } else if let Some(e) = &p.edition {
            header = header
                .child(format!(
                    "Текстовый просмотр · файлов {} · {} КиБ · скрыто ссылок и HTML {}",
                    e.files(),
                    e.bytes().div_ceil(1024),
                    e.hidden
                ))
                .child(
                    "Сохранится новый HTML вне хранилища. Старые копии останутся без изменений.",
                );
            if !e.removed.is_empty() {
                body = body.child(div().text_color(self.accent()).child(format!(
                    "Не войдут в новую версию ({})\n{}",
                    e.removed.len(),
                    e.removed.join("\n")
                )))
            }
            body = body.child(e.preview.clone());
            actions = actions
                .child(
                    button("site-back", "Назад").on_click(cx.listener(|s, _, _, cx| {
                        if let Some(p) = &mut s.publish {
                            p.edition = None;
                            p.error.clear()
                        }
                        cx.notify()
                    })),
                )
                .child(button("site-save", "Сохранить HTML…").on_click(cx.listener(
                    |s, _, w, cx| {
                        if let Some(file) = rfd::FileDialog::new()
                            .add_filter("HTML", &["html"])
                            .set_file_name("index.html")
                            .save_file()
                        {
                            s.save_publish(&file, w, cx)
                        }
                    },
                )));
        } else if let Some(plan) = &p.plan {
            let query = p.input.read(cx).value().to_lowercase();
            let rows = if p.folders {
                plan.folders()
                    .map(|(f, status)| (f, status, None))
                    .collect()
            } else {
                plan.rows()
            };
            let count = rows.iter().filter(|r| r.2 == Some(true)).count();
            let rows: Vec<_> = rows
                .into_iter()
                .filter(|(path, status, _)| {
                    path.to_lowercase().contains(&query) || status.to_lowercase().contains(&query)
                })
                .collect();
            let offset = p.offset.min(rows.len().saturating_sub(1) / 100 * 100);
            header=header.child(if p.folders{"Нажмите на папку, чтобы сменить правило. Ближайшая папка задаёт выбор. publish: false всегда исключается.".into()}else{format!("Выбрано файлов · {count}. Ссылки на исключённые страницы и внешние сайты скрываются.")})
                .child(Input::new(&p.input));
            for (i, &(path, status, checked)) in rows.iter().enumerate().skip(offset).take(100) {
                let name = path.to_owned();
                let enabled = p.folders || checked.is_some();
                let mark = match checked {
                    Some(true) => "☑",
                    Some(false) => "☐",
                    None if p.folders => "▸",
                    None => "–",
                };
                body = body.child(
                    div()
                        .id(("site-entry", i))
                        .flex()
                        .items_center()
                        .gap_2()
                        .py_1()
                        .px_2()
                        .rounded_md()
                        .child(div().text_color(self.accent()).child(mark))
                        .child(div().flex_1().min_w_0().child(name.clone()))
                        .child(div().text_sm().child(status.to_owned()))
                        .when(enabled, |d| {
                            d.cursor_pointer()
                                .hover(|b| b.bg(self.selected()))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(p) = &mut s.publish
                                        && !p.busy
                                        && let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut)
                                    {
                                        if p.folders {
                                            plan.cycle(&name)
                                        } else {
                                            plan.toggle(&name)
                                        }
                                        cx.notify()
                                    }
                                }))
                        }),
                )
            }
            if rows.is_empty() {
                body = body.child("Нет совпадений")
            }
            if rows.len() > 100 {
                header = header.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(button("site-prev", "‹").on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(p) = &mut s.publish {
                                    p.offset = offset.saturating_sub(100)
                                }
                                cx.notify()
                            },
                        )))
                        .child(format!(
                            "{}–{} из {}",
                            offset + 1,
                            (offset + 100).min(rows.len()),
                            rows.len()
                        ))
                        .child(button("site-next", "›").on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(p) = &mut s.publish {
                                    p.offset = offset + 100
                                }
                                cx.notify()
                            },
                        ))),
                )
            }
            actions = actions
                .child(
                    button(
                        "site-folder",
                        if p.folders {
                            "Файлы"
                        } else {
                            "Папки"
                        },
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        if let Some(p) = &mut s.publish {
                            p.folders = !p.folders;
                            p.offset = 0;
                            p.input.update(cx, |q, cx| q.set_value("", w, cx))
                        }
                        cx.notify()
                    })),
                )
                .child(
                    button("site-linked", "Добавить связанные").on_click(cx.listener(
                        |s, _, _, cx| {
                            if let Some(p) = &mut s.publish
                                && let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut)
                            {
                                plan.linked();
                                cx.notify()
                            }
                        },
                    )),
                )
                .child(
                    button("site-preview", "Предпросмотр")
                        .on_click(cx.listener(|s, _, _, cx| s.review_publish(cx))),
                );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(
                div()
                    .w_full()
                    .h_full()
                    .max_w(px(760.))
                    .max_h(px(680.))
                    .bg(self.panel())
                    .rounded_lg()
                    .shadow_lg()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_xl()
                            .child("Опубликовать изменения · Локальный сайт"),
                    )
                    .child(header)
                    .child(body)
                    .when(!p.error.is_empty(), |d| d.child(p.error.clone()))
                    .child(
                        actions.flex_wrap().child(
                            button("site-dismiss", "Закрыть")
                                .on_click(cx.listener(|s, _, w, cx| s.close_publish(w, cx))),
                        ),
                    ),
            )
    }
}
