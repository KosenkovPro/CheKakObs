use super::*;
use std::path::PathBuf;
use vault::pair::Pair;
#[derive(Default)]
pub(super) struct Panel {
    token: Arc<()>,
    pub plan: Option<Pair>,
    pub busy: bool,
    writing: bool,
    pub message: String,
    pub review: bool,
    pub detail: Option<(String, [Option<String>; 2])>,
    peer: Option<PathBuf>,
    offset: usize,
}
enum Pick {
    Side(Option<usize>),
    Both,
    Compare,
}
impl Desk {
    pub(super) fn begin_pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&Cmd::Pair) || !self.sync(w, cx) {
            return;
        }
        self.view_focus.focus(w, cx);
        self.pairing = Some(Panel::default());
        cx.notify();
    }
    pub(super) fn close_pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.pairing {
            if p.writing {
                return;
            }
            if p.detail.take().is_some() || std::mem::take(&mut p.review) {
                cx.notify();
                return;
            }
        }
        self.pairing = None;
        self.focus_document(w, cx);
        cx.notify()
    }
    pub(super) fn scan_pair(&mut self, peer: PathBuf, cx: &mut Context<Self>) {
        let Some(p) = &mut self.pairing else { return };
        if p.busy {
            return;
        }
        *p = Panel {
            busy: true,
            peer: Some(peer.clone()),
            ..Default::default()
        };
        let token = p.token.clone();
        let v = self.v.clone();
        let task = cx.background_executor().spawn(async move { v.pair(&peer) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.pairing
                    && Arc::ptr_eq(&p.token, &token)
                {
                    p.busy = false;
                    match result {
                        Ok(plan) => p.plan = Some(plan),
                        Err(e) => p.message = e,
                    }
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }
    fn pick_pair(&mut self, i: usize, what: Pick, cx: &mut Context<Self>) {
        let Some(p) = &mut self.pairing else { return };
        let Some(plan) = &mut p.plan else { return };
        if p.review || p.busy {
            return;
        }
        p.message.clear();
        match what {
            Pick::Compare => match plan.compare(i) {
                Ok(values) => p.detail = Some((plan.rows()[i].path().into(), values)),
                Err(e) => p.message = e,
            },
            Pick::Both => {
                if let Err(e) = plan.keep_both(i) {
                    p.message = e
                }
            }
            Pick::Side(source) => plan.choose(i, source),
        }
        cx.notify()
    }
    pub(super) fn compare_pair(&mut self, i: usize, cx: &mut Context<Self>) {
        self.pick_pair(i, Pick::Compare, cx)
    }
    pub(super) fn confirm_pair(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sync(w, cx) {
            return;
        }
        let Some(p) = &mut self.pairing else { return };
        let Some(plan) = &p.plan else { return };
        if p.busy || !plan.can_apply() || p.detail.is_some() {
            return;
        }
        if let Some(r) = plan.rows().iter().find(|r| {
            r.source() == Some(1) && r.deleting() && self.tabs.iter().any(|t| t.n.path == r.path())
        }) {
            p.message = format!("Перед удалением закройте вкладку · {}", r.path());
            cx.notify();
            return;
        }
        if !p.review {
            p.review = true;
            p.offset = 0;
            p.message.clear();
            cx.notify();
            return;
        }
        let Some(plan) = p.plan.take() else { return };
        p.busy = true;
        p.writing = true;
        p.review = false;
        p.message.clear();
        let token = p.token.clone();
        let task = cx.background_executor().spawn(async move { plan.apply() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.pairing
                    && Arc::ptr_eq(&p.token, &token)
                {
                    p.busy = false;
                    p.writing = false;
                    p.message = match result {
                        Ok(n) => format!(
                            "Готово · обработано {n}. Для повторного сравнения нажмите «Обновить»."
                        ),
                        Err(e) => {
                            format!("{e}. Часть действий могла завершиться. Нажмите «Обновить».")
                        }
                    };
                    s.status = p.message.clone();
                    s.v = Arc::new((*s.v).clone());
                    s.build_graph(true, cx);

                    s.refresh(cx);
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }
    pub(super) fn pair_view(&self, p: &Panel, cx: &Context<Self>) -> impl IntoElement {
        let button = |id: usize, label: &'static str, selected: bool| {
            div()
                .id(("pair-control", id))
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .bg(if selected {
                    self.accent()
                } else {
                    self.selected()
                })
                .when(selected, |d| d.text_color(rgb(0xffffff)))
                .hover(|b| b.bg(self.accent()).text_color(rgb(0xffffff)))
                .child(label)
        };
        let mut actions = div().flex().flex_wrap().gap_2().items_center();
        let mut body = div()
            .id(if p.detail.is_some() {
                "pair-detail"
            } else if p.review {
                "pair-review"
            } else {
                "pair-changes"
            })
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut header = div().flex().flex_col().gap_1();
        if let Some(peer) = &p.peer {
            header = header.child(div().text_sm().child(format!(
                "Местная · {}    ⇄    Вторая · {}",
                self.v.name().unwrap_or_default(),
                peer.display()
            )));
        }
        if p.busy {
            body = body.child(if p.writing {
                "Применяем изменения…"
            } else {
                "Сравниваем файлы…"
            })
        } else if let Some((path, copies)) = &p.detail {
            header = header.child(path.clone());
            let mut columns = div().flex().gap_3();
            for (i, text) in copies.iter().enumerate() {
                let preview = match text {
                    Some(t) if t.len() > 30000 => {
                        format!("{}\n… показано начало", &t[..t.floor_char_boundary(30000)])
                    }
                    Some(t) => t.clone(),
                    None => "Файл отсутствует".into(),
                };
                columns = columns.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .p_3()
                        .rounded_md()
                        .bg(self.selected())
                        .child(div().text_lg().child(if i == 0 {
                            "Местная"
                        } else {
                            "Вторая"
                        }))
                        .child(div().child(preview)),
                )
            }
            body = body.child(columns);
        } else {
            if !p.review {
                actions = actions.child(button(0, "Выбрать папку…", p.peer.is_none()).on_click(
                    cx.listener(|s, _, _, cx| {
                        if let Some(path) = rfd::FileDialog::new().pick_folder() {
                            s.scan_pair(path, cx)
                        }
                    }),
                ));
                if let Some(peer) = p.peer.clone() {
                    actions =
                        actions.child(button(1, "Обновить", false).on_click(
                            cx.listener(move |s, _, _, cx| s.scan_pair(peer.clone(), cx)),
                        ))
                }
            }
            if let Some(plan) = &p.plan {
                let selected = plan.rows().iter().filter(|r| r.source().is_some()).count();
                let deleted = plan.rows().iter().filter(|r| r.deleting()).count();
                header = header.child(format!(
                    "Совпадают {}  ·  Выбрано {selected}  ·  В корзину {deleted}  ·  Пропуск {}",
                    plan.equal(),
                    plan.rows().len() - selected
                ));
                header=header.child(if p.review{"Проверьте направления. Предыдущие версии сохранятся в истории. Совпадающие файлы станут основой следующего сравнения."}else{"Выберите, какую версию оставить в обеих папках. Если она отсутствует, вторая копия попадёт в корзину."});
                let rows: Vec<_> = plan
                    .rows()
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| !p.review || r.source().is_some())
                    .collect();
                if rows.is_empty() {
                    body = body.child(if plan.can_apply() {
                        "Подтвердите совпадающие версии для следующих сравнений."
                    } else {
                        "Изменений нет"
                    })
                }
                if rows.len() > 60 {
                    header = header.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(button(2, "‹", false).on_click(cx.listener(|s, _, _, cx| {
                                if let Some(p) = &mut s.pairing {
                                    p.offset = p.offset.saturating_sub(60)
                                }
                                cx.notify()
                            })))
                            .child(format!(
                                "{}–{} из {}",
                                p.offset + 1,
                                (p.offset + 60).min(rows.len()),
                                rows.len()
                            ))
                            .child(button(3, "›", false).on_click(cx.listener({
                                let len = rows.len();
                                move |s, _, _, cx| {
                                    if let Some(p) = &mut s.pairing
                                        && p.offset + 60 < len
                                    {
                                        p.offset += 60
                                    }
                                    cx.notify()
                                }
                            }))),
                    )
                }

                for (i, r) in rows.into_iter().skip(p.offset).take(60) {
                    let sizes = r
                        .sizes()
                        .map(|n| n.map_or_else(|| "нет".into(), |v| format!("{v} Б")));
                    let mut line = div()
                        .py_2()
                        .border_b_1()
                        .border_color(self.selected())
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().child(format!(
                            "{}{}",
                            if r.conflict() {
                                "Конфликт · "
                            } else {
                                ""
                            },
                            r.path()
                        )));
                    let mut tools = div().flex().flex_wrap().gap_1().items_center().text_sm();
                    if !p.review && r.issue().is_none() {
                        let base = 10 + i * 6;
                        tools = tools.child(
                            button(base, "Сравнить", false)
                                .on_click(cx.listener(move |s, _, _, cx| s.compare_pair(i, cx))),
                        );
                        for (j, (label, source)) in [
                            ("Пропустить", None),
                            ("Местная", Some(0)),
                            ("Вторая", Some(1)),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            if source.is_some_and(|i| !r.available(i)) {
                                continue;
                            }
                            tools = tools.child(
                                button(
                                    base + 1 + j,
                                    label,
                                    r.source() == source && r.kept().is_none(),
                                )
                                .on_click(cx.listener(
                                    move |s, _, _, cx| s.pick_pair(i, Pick::Side(source), cx),
                                )),
                            )
                        }
                        if r.conflict() && r.sizes().iter().all(Option::is_some) {
                            tools =
                                tools.child(button(base + 4, "Обе", r.kept().is_some()).on_click(
                                    cx.listener(move |s, _, _, cx| s.pick_pair(i, Pick::Both, cx)),
                                ))
                        }
                    }
                    if r.issue().is_none() {
                        tools = tools.child(format!("{} / {}", sizes[0], sizes[1]))
                    }
                    tools = tools.child(
                        div()
                            .text_color(if r.deleting() {
                                rgb(0xd46a56)
                            } else {
                                self.accent()
                            })
                            .child(r.action().to_owned()),
                    );
                    line = line.child(tools);
                    if let Some(copy) = r.kept() {
                        line=line.child(format!("Местная останется основной. Вторая сохранится в обеих папках как {copy}"))
                    }
                    body = body.child(line);
                }
                if plan.can_apply() {
                    actions = actions.child(
                        button(
                            4,
                            if p.review {
                                "Применить"
                            } else {
                                "Проверить изменения"
                            },
                            true,
                        )
                        .on_click(cx.listener(|s, _, w, cx| s.confirm_pair(w, cx))),
                    )
                }
            } else if p.peer.is_none() {
                body=body.child("Выберите вторую папку. Сравнение охватывает заметки Markdown и вложенные папки. Вложения, настройки и скрытые файлы не затрагиваются. Перед записью вы увидите список изменений.")
            }
        }
        if !p.writing {
            actions = actions.child(
                button(
                    5,
                    if p.review || p.detail.is_some() {
                        "Назад"
                    } else {
                        "Закрыть"
                    },
                    false,
                )
                .on_click(cx.listener(|s, _, w, cx| s.close_pair(w, cx))),
            )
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
                    .max_w(px(890.))
                    .max_h(px(720.))
                    .bg(self.panel())
                    .rounded_lg()
                    .shadow_lg()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(div().text_xl().child("Синхронизация · Две папки"))
                    .child(header)
                    .child(body)
                    .when(!p.message.is_empty(), |d| d.child(p.message.clone()))
                    .child(actions),
            )
    }
}
