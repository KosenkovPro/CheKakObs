use super::*;
mod agent;
use vault::publish::{Edition, FileState, Plan};
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    New,
    Changed,
    Unchanged,
    Removed,
    Selected,
    Blocked,
}
impl Filter {
    fn accepts(self, plan: &Plan, path: &str, checked: Option<bool>) -> bool {
        match self {
            Self::All => true,
            Self::New => checked.is_some() && plan.file_state(path) == FileState::New,
            Self::Changed => checked.is_some() && plan.file_state(path) == FileState::Changed,
            Self::Unchanged => checked.is_some() && plan.file_state(path) == FileState::Unchanged,
            Self::Removed => checked != Some(true) && plan.previously_published(path),
            Self::Selected => checked == Some(true),
            Self::Blocked => checked.is_none(),
        }
    }
}
struct SiteForm {
    title: Entity<InputState>,
    options: vault::publish::Site,
    previous_query: String,
}
pub(super) struct Panel {
    site: Option<SiteForm>,
    note: Option<String>,
    token: Arc<()>,
    pub input: Entity<InputState>,
    _subscription: Subscription,
    pub plan: Option<Arc<Plan>>,
    pub edition: Option<Arc<Edition>>,
    pub(super) visual: Option<web::Preview>,
    text_page: usize,
    review_version: u64,
    pub busy: bool,
    folders: bool,
    exceptions: bool,
    filter: Filter,
    changes: bool,
    pub error: String,
    offset: usize,
}
const TEXT_PAGE: usize = 16384;
type SiteRow<'a> = (&'a str, &'a str, Option<bool>);
impl Panel {
    fn visible_rows<'a>(&self, plan: &'a Plan, query: &str) -> (Vec<SiteRow<'a>>, usize) {
        let p = self;
        let rows = if p.exceptions {
            plan.exceptions()
                .map(|(path, selected, approved)| {
                    (
                        path,
                        if approved {
                            "Подтверждено"
                        } else if selected {
                            "Проверить"
                        } else {
                            "Снято"
                        },
                        Some(selected),
                    )
                })
                .collect()
        } else if p.folders {
            plan.folders()
                .map(|(f, status)| (f, status, None))
                .collect()
        } else {
            plan.rows()
        };
        let count = rows.iter().filter(|r| r.2 == Some(true)).count();
        let rows: Vec<_> = rows
            .into_iter()
            .filter(|(path, status, checked)| {
                p.exceptions
                    || ((p.folders || p.filter.accepts(plan, path, *checked))
                        && (query.is_empty()
                            || path.to_lowercase().contains(query)
                            || status.to_lowercase().contains(query)))
            })
            .collect();
        (rows, count)
    }
}
impl Desk {
    fn prompt_publish_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .publish
            .as_ref()
            .and_then(|p| p.note.as_deref())
            .and_then(|p| std::path::Path::new(p).file_stem())
            .map(|n| format!("{}.html", n.to_string_lossy()))
            .unwrap_or_else(|| "index.html".into());
        let Some(p) = self.publish.as_mut() else {
            return;
        };
        let Some(edition) = p.edition.clone() else {
            return;
        };
        if p.busy {
            return;
        }
        if edition.strict_line_breaks() != self.workspace.strict_line_breaks {
            p.error = "Обновите просмотр после изменения режима переносов".into();
            cx.notify();
            return;
        }
        let dialog = rfd::AsyncFileDialog::new()
            .add_filter("HTML", &["html"])
            .set_file_name(name)
            .save_file();
        let owner = w.window_handle();
        p.busy = true;
        p.error.clear();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let file = dialog.await;
            let _ = owner.update(cx, |_, w, cx| {
                let _ =
                    this.update(cx, |d, cx| {
                        let Some(p) = d.publish.as_mut().filter(|p| {
                            p.edition.as_ref().is_some_and(|e| Arc::ptr_eq(e, &edition))
                        }) else {
                            return;
                        };
                        p.busy = false;
                        if let Some(file) = file {
                            d.save_publish(file.path(), w, cx);
                        }
                        cx.notify();
                    });
            });
        })
        .detach();
    }
    pub(super) fn begin_publish(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&Cmd::Publish) || !self.sync(w, cx) {
            return;
        }
        self.start_edition(None, w, cx)
    }
    pub(super) fn begin_note_export(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&Cmd::ExportNote) || !self.sync(w, cx) {
            return;
        }
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        self.start_edition(Some((t.n.path.clone(), t.n.rev.clone())), w, cx)
    }
    fn start_edition(
        &mut self,
        note: Option<(String, String)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Поиск по пути или состоянию"));
        let subscription = cx.observe(&input, |s, _, cx| {
            if let Some(p) = &mut s.publish {
                p.offset = 0
            }
            cx.notify()
        });
        let token = Arc::new(());
        self.publish = Some(Panel {
            site: None,
            note: note.as_ref().map(|(path, _)| path.clone()),
            input: input.clone(),
            _subscription: subscription,
            token: token.clone(),
            plan: None,
            edition: None,
            visual: None,
            text_page: 0,
            review_version: 0,
            busy: true,
            folders: false,
            exceptions: false,
            filter: Filter::All,
            changes: false,
            error: String::new(),
            offset: 0,
        });
        if let Some((path, revision)) = note {
            let v = self.v.clone();
            let window = w.window_handle();
            let task = cx.background_executor().spawn(async move {
                v.note_export(&path, &revision).and_then(|plan| {
                    let edition = plan.review(&v)?;
                    Ok((plan, edition))
                })
            });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = window.update(cx, |_, w, cx| {
                    let _ = this.update(cx, |s, cx| {
                        let Some(p) = s.publish.as_mut().filter(|p| Arc::ptr_eq(&p.token, &token))
                        else {
                            return;
                        };
                        p.busy = false;
                        match result {
                            Ok((plan, edition)) => {
                                p.plan = Some(Arc::new(plan));
                                p.edition = Some(Arc::new(edition));
                                s.toggle_site(w, cx);
                            }
                            Err(e) => p.error = e,
                        }
                        cx.notify();
                    });
                });
            })
            .detach();
            cx.notify();
            return;
        }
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
    fn configure_site(&mut self, apply: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.publish.as_mut() else {
            return;
        };
        if p.busy || p.note.is_some() || p.edition.is_some() {
            return;
        }
        let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut) else {
            return;
        };
        p.error.clear();
        p.offset = 0;
        if let Some(form) = &p.site {
            if apply {
                let mut options = form.options.clone();
                options.name = form.title.read(cx).value().to_string();
                if let Err(message) = plan.configure(options) {
                    p.error = message;
                    cx.notify();
                    return;
                }
            }
            let previous = form.previous_query.clone();
            p.site = None;
            p.input.update(cx, |q, cx| {
                q.set_value(previous, w, cx);
                q.focus(w, cx);
            });
        } else {
            let options = plan.site().clone();
            let title = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("Заметки")
                    .default_value(options.name.clone())
            });
            let previous_query = p.input.read(cx).value().to_string();
            p.input.update(cx, |q, cx| q.set_value("", w, cx));
            title.update(cx, |t, cx| t.focus(w, cx));
            p.site = Some(SiteForm {
                title,
                options,
                previous_query,
            });
        }
        cx.notify();
    }
    pub(super) fn review_publish(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.publish else { return };
        if p.busy {
            return;
        }
        if p.site.is_some() {
            return;
        }
        let Some(plan) = p.plan.clone() else { return };
        if let Some(i) = plan
            .exceptions()
            .position(|(_, selected, approved)| selected && !approved)
        {
            p.exceptions = true;
            p.folders = false;
            p.offset = i / 100 * 100;
            p.error.clear();
            cx.notify();
            return;
        }
        p.busy = true;
        p.review_version += 1;
        p.edition = None;
        {
            p.visual = None;
        }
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
                        Ok(edition) => {
                            p.text_page = 0;
                            p.changes = false;
                            p.edition = Some(Arc::new(edition));
                        }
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
        if edition.strict_line_breaks() != self.workspace.strict_line_breaks {
            p.error = "Обновите просмотр после изменения режима переносов".into();
            cx.notify();
            return;
        }
        match plan.export(&self.v, edition, file) {
            Ok(()) => {
                self.status = format!("HTML сохранён · {}", file.display());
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
        let visual = p.visual.is_some();
        let single = p.note.is_some();
        let mut actions = div().flex().flex_wrap().gap_2().items_center();
        let mut body = div()
            .id((
                if p.edition.is_some() && p.changes {
                    "site-changes"
                } else if p.edition.is_some() {
                    "site-review"
                } else if p.site.is_some() {
                    "site-settings"
                } else if p.exceptions {
                    "site-exceptions"
                } else if p.folders {
                    "site-folders"
                } else {
                    "site-files"
                },
                if p.edition.is_some() {
                    p.text_page
                } else {
                    p.offset + p.filter as usize
                },
            ))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut header = div().flex().flex_col().gap_2();
        if p.busy {
            body = body.child(if p.edition.is_some() {
                "Выберите новый файл HTML вне хранилища…"
            } else {
                "Проверяем файлы…"
            })
        } else if let Some(e) = &p.edition {
            header = header
                .child(format!(
                    "{} · файлов {} · {} КиБ · скрыто ссылок и HTML {} · {}",
                    if p.changes {
                        "Изменения"
                    } else if visual {
                        "Локальный HTML"
                    } else {
                        "Текстовый просмотр"
                    },
                    e.files(),
                    e.bytes().div_ceil(1024),
                    e.hidden,
                    if e.strict_line_breaks() { "Строгие переносы" } else { "Одиночные переносы" }
                ))
                .child(
                    if single {"Локальная копия без свойств и комментариев. Для PDF выберите «Печать / PDF» или откройте сохранённый HTML в браузере."} else {"Сохранится новый HTML вне хранилища. Старые копии останутся без изменений."},
                );
            if e.strict_line_breaks() != self.workspace.strict_line_breaks {
                header = header.child(
                    "Режим переносов изменился. Обновите просмотр перед сохранением или печатью.",
                );
            }
            actions = actions.child(
                button("edition-refresh", "Обновить")
                    .on_click(cx.listener(|s, _, _, cx| s.review_publish(cx))),
            );
            if !single {
                header = header.child(format!(
                    "Добавится {} · изменено {} · без изменений {} · не войдёт {}",
                    e.added,
                    e.changed,
                    e.files() - e.added - e.changed,
                    e.removed.len()
                ));
                actions = actions.child(
                    button(
                        "site-changes",
                        if p.changes {
                            "Текст"
                        } else {
                            "Изменения"
                        },
                    )
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(p) = &mut s.publish {
                            {
                                p.visual = None;
                            }
                            p.changes = !p.changes;
                            p.text_page = 0;
                        }
                        cx.notify();
                    })),
                );
            }
            if !visual {
                let text = if p.changes { &e.changes } else { &e.preview };
                let pages = text.len().div_ceil(TEXT_PAGE).max(1);
                let current = p.text_page.min(pages - 1);
                let start = text.floor_char_boundary(current * TEXT_PAGE);
                let end = text.floor_char_boundary((current + 1) * TEXT_PAGE);
                body = body.child(text[start..end].to_owned());
                if pages > 1 {
                    header = header.child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(button("review-prev", "‹").on_click(cx.listener(
                                |s, _, _, cx| {
                                    if let Some(p) = &mut s.publish {
                                        p.text_page = p.text_page.saturating_sub(1);
                                        cx.notify()
                                    }
                                },
                            )))
                            .child(format!("Страница {} из {pages}", current + 1))
                            .child(button("review-next", "›").on_click(cx.listener(
                                move |s, _, _, cx| {
                                    if let Some(p) = &mut s.publish {
                                        p.text_page = (p.text_page + 1).min(pages - 1);
                                        cx.notify()
                                    }
                                },
                            ))),
                    );
                }
            }
            {
                if let Some(site) = &p.visual {
                    body = div()
                        .id("site-visual")
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .flex_1()
                        .child(site.view());
                    #[cfg(not(windows))]
                    {
                        actions = actions.child(button("edition-focus", "Показать окно").on_click(
                            cx.listener(|d, _, _, cx| {
                                if let Some(p) = &mut d.publish
                                    && let Some(view) = &p.visual
                                {
                                    p.error = view.focus().err().unwrap_or_default();
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                    if site.printable()
                        && e.strict_line_breaks() == self.workspace.strict_line_breaks
                    {
                        actions = actions.child(button("edition-print", "Печать / PDF…").on_click(
                            cx.listener(|s, _, _, cx| {
                                if let Some(panel) = &mut s.publish
                                    && let Some(view) = &panel.visual
                                {
                                    panel.error = view.print().err().unwrap_or_default();
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                }
                actions = actions.child(
                    button(
                        "review-mode",
                        if visual {
                            "Текст"
                        } else if single {
                            "Предпросмотр"
                        } else {
                            "Вид сайта"
                        },
                    )
                    .on_click(cx.listener(|d, _, w, cx| {
                        if let Some(panel) = &mut d.publish {
                            panel.changes = false;
                            panel.text_page = 0;
                        }
                        d.toggle_site(w, cx)
                    })),
                );
            }
            if !single {
                actions = actions.child(button("site-back", "Назад").on_click(cx.listener(
                    |s, _, _, cx| {
                        if let Some(p) = &mut s.publish {
                            {
                                p.visual = None;
                            }
                            p.edition = None;
                            p.error.clear()
                        }
                        cx.notify()
                    },
                )));
            }
            if e.strict_line_breaks() == self.workspace.strict_line_breaks {
                actions = actions.child(
                    button("site-save", "Сохранить HTML…")
                        .on_click(cx.listener(|s, _, w, cx| s.prompt_publish_file(w, cx))),
                );
            }
        } else if single {
            if p.plan.is_some() {
                actions = actions.child(
                    button("retry-review", "Повторить просмотр")
                        .on_click(cx.listener(|s, _, _, cx| s.review_publish(cx))),
                );
            }
        } else if let (Some(form), Some(plan)) = (&p.site, &p.plan) {
            let query = p.input.read(cx).value().to_lowercase();
            let paths: Vec<_> = plan
                .selected_notes()
                .filter(|path| query.is_empty() || path.to_lowercase().contains(&query))
                .collect();
            let offset = p.offset.min(paths.len().saturating_sub(1) / 100 * 100);
            header = header
                .child("Название сайта")
                .child(Input::new(&form.title))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(
                            button(
                                "site-outline",
                                if form.options.hide_outline {
                                    "Оглавление · выкл."
                                } else {
                                    "Оглавление · вкл."
                                },
                            )
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(f) = s.publish.as_mut().and_then(|p| p.site.as_mut()) {
                                    f.options.hide_outline = !f.options.hide_outline;
                                    cx.notify();
                                }
                            })),
                        )
                        .child(button("site-auto", "Автоматически").on_click(cx.listener(
                            |s, _, _, cx| {
                                if let Some(f) = s.publish.as_mut().and_then(|p| p.site.as_mut()) {
                                    f.options.home = None;
                                    cx.notify();
                                }
                            },
                        )))
                        .child(
                            button(
                                "site-backlinks",
                                if form.options.hide_backlinks {
                                    "Обратные ссылки · выкл."
                                } else {
                                    "Обратные ссылки · вкл."
                                },
                            )
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(f) = s.publish.as_mut().and_then(|p| p.site.as_mut()) {
                                    f.options.hide_backlinks = !f.options.hide_backlinks;
                                    cx.notify();
                                }
                            })),
                        ),
                )
                .child(format!(
                    "Стартовая заметка · {}",
                    form.options.home.as_deref().unwrap_or("Первая по пути")
                ))
                .child(div().text_sm().child(
                    "Выберите из отмеченных заметок. Настройки сохранятся после экспорта HTML.",
                ))
                .child(Input::new(&p.input));
            if paths.is_empty() {
                body = body.child("Подходящих отмеченных заметок нет");
            }
            for (i, &path) in paths.iter().enumerate().skip(offset).take(100) {
                let chosen = path.to_owned();
                body = body.child(
                    div()
                        .id(("site-home", i))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .when(form.options.home.as_deref() == Some(path), |d| {
                            d.bg(self.selected())
                        })
                        .hover(|d| d.bg(self.selected()))
                        .child(chosen.clone())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(f) = s.publish.as_mut().and_then(|p| p.site.as_mut()) {
                                f.options.home = Some(chosen.clone());
                                cx.notify();
                            }
                        })),
                );
            }
            if paths.len() > 100 {
                actions = actions.child(format!(
                    "{} / {}",
                    offset / 100 + 1,
                    paths.len().div_ceil(100)
                ));
                for (id, label, next) in [
                    ("home-prev", "‹", offset.saturating_sub(100)),
                    ("home-next", "›", offset + 100),
                ] {
                    if next != offset && next < paths.len() {
                        actions = actions.child(button(id, label).on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(p) = &mut s.publish {
                                    p.offset = next;
                                    cx.notify();
                                }
                            },
                        )));
                    }
                }
            }
            actions = actions
                .child(
                    button("site-apply", "Применить")
                        .on_click(cx.listener(|s, _, w, cx| s.configure_site(true, w, cx))),
                )
                .child(
                    button("site-discard", "Отмена")
                        .on_click(cx.listener(|s, _, w, cx| s.configure_site(false, w, cx))),
                );
        } else if let Some(plan) = &p.plan {
            let query = p.input.read(cx).value().to_lowercase();
            let conflicts = plan.exceptions().collect::<Vec<_>>();
            let pending = conflicts
                .iter()
                .filter(|(_, selected, approved)| *selected && !*approved)
                .count();
            let (rows, count) = p.visible_rows(plan, &query);
            let offset = p.offset.min(rows.len().saturating_sub(1) / 100 * 100);
            if p.exceptions {
                header=header.child("Заметки с publish: true в исключённых папках")
                    .child(format!("Выбрано {count} из {} · ждут подтверждения {pending}. Снимите лишние отметки и подтвердите выбор на этой странице. Изображения из исключённых папок останутся скрыты.",conflicts.len()));
            } else {
                if !conflicts.is_empty() {
                    header = header.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(button("site-exceptions", "Проверить исключения").on_click(
                                cx.listener(|s, _, _, cx| {
                                    if let Some(p) = &mut s.publish {
                                        p.exceptions = true;
                                        p.folders = false;
                                        p.offset = 0;
                                        p.error.clear();
                                    }
                                    cx.notify();
                                }),
                            ))
                            .child(format!(
                                "publish: true · {} · не подтверждено {pending}",
                                conflicts.len()
                            )),
                    );
                }
                header=header.child(if p.folders{"Нажмите на папку, чтобы сменить правило. Заметки с publish: true в исключённых папках требуют подтверждения. publish: false всегда исключается.".into()}else{format!("Выбрано файлов · {count}. Ссылки на исключённые страницы и внешние сайты скрываются.")})
                .child(Input::new(&p.input));
            }
            if !p.exceptions && !p.folders {
                let mut tabs = div().flex().flex_wrap().gap_1().text_sm();
                for (id, label, filter) in [
                    ("site-any", "Все", Filter::All),
                    ("site-new", "Новые", Filter::New),
                    ("site-changed", "Изменены", Filter::Changed),
                    ("site-same", "Без изменений", Filter::Unchanged),
                    ("site-removed", "Не войдут", Filter::Removed),
                    ("site-selected", "Выбраны", Filter::Selected),
                    ("site-blocked", "Недоступны", Filter::Blocked),
                ] {
                    tabs = tabs.child(
                        button(id, label)
                            .px_2()
                            .when(p.filter == filter, |d| d.bg(self.accent()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.publish {
                                    p.filter = filter;
                                    p.offset = 0;
                                }
                                cx.notify();
                            })),
                    );
                }
                header = header.child(tabs);
                let mut batch = div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .child(format!("Найдено {}", rows.len()));
                for (id, label, value) in [
                    ("site-check", "Выбрать на странице", true),
                    ("site-uncheck", "Снять на странице", false),
                ] {
                    let paths: Vec<_> = rows
                        .iter()
                        .skip(offset)
                        .take(100)
                        .filter(|r| r.2 == Some(!value))
                        .map(|r| r.0.to_owned())
                        .collect();
                    if paths.is_empty() {
                        continue;
                    }
                    batch =
                        batch.child(button(id, label).on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = &mut s.publish
                                && !p.busy
                                && let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut)
                            {
                                for path in &paths {
                                    plan.toggle(path);
                                }
                                cx.notify();
                            }
                        })));
                }
                header = header.child(batch);
            }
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
                        .child(div().flex_1().min_w_0().child(name.clone()).when(
                            p.exceptions,
                            |d| {
                                d.child(div().text_xs().child(format!(
                                    "Исключена папка · {}",
                                    plan.exception_folder(path).unwrap_or_default()
                                )))
                            },
                        ))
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
            if p.exceptions {
                let paths: Vec<_> = conflicts
                    .iter()
                    .skip(offset)
                    .take(100)
                    .filter(|(_, selected, approved)| *selected && !*approved)
                    .map(|(path, _, _)| path.to_string())
                    .collect();
                actions = actions.child(button("site-all", "Все файлы").on_click(cx.listener(
                    |s, _, _, cx| {
                        if let Some(p) = &mut s.publish {
                            p.exceptions = false;
                            p.offset = 0;
                        }
                        cx.notify();
                    },
                )));
                if count > 0 {
                    actions = actions.child(
                        button("site-exceptions-none", "Снять все отметки").on_click(cx.listener(
                            |s, _, _, cx| {
                                if let Some(p) = &mut s.publish
                                    && !p.busy
                                    && let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut)
                                {
                                    plan.dismiss_exceptions();
                                    p.error.clear();
                                    cx.notify();
                                }
                            },
                        )),
                    );
                }
                if !paths.is_empty() {
                    actions =
                        actions.child(button("site-confirm", "Подтвердить на странице").on_click(
                            cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.publish
                                    && !p.busy
                                    && let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut)
                                {
                                    for path in &paths {
                                        plan.approve_exception(path);
                                    }
                                    if let Some(i) = plan
                                        .exceptions()
                                        .position(|(_, selected, approved)| selected && !approved)
                                    {
                                        p.offset = i / 100 * 100;
                                    }
                                    cx.notify();
                                }
                            }),
                        ));
                }
            } else {
                actions = actions
                    .child(
                        button("site-configure", "Сайт")
                            .on_click(cx.listener(|s, _, w, cx| s.configure_site(false, w, cx))),
                    )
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
                    );
            }
            actions = actions.child(
                button(
                    "site-preview",
                    if pending > 0 {
                        "К проверке"
                    } else {
                        "Предпросмотр"
                    },
                )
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
                    .max_w(px(if visual { 1320. } else { 760. }))
                    .max_h(px(if visual { 980. } else { 680. }))
                    .bg(self.panel())
                    .rounded_lg()
                    .shadow_lg()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div().text_xl().child(
                            p.note
                                .as_ref()
                                .map(|path| format!("Экспорт · {path}"))
                                .unwrap_or_else(|| {
                                    "Опубликовать изменения · Локальный сайт".into()
                                }),
                        ),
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
