use super::*;
use yaml::PropertyRename;
mod mcp;

pub(super) struct Batch {
    source: Arc<Catalog>,
    review: mcp::Review,
    index: Option<usize>,
    pub(super) input: Entity<InputState>,
    generation: Arc<()>,
    draft_name: String,
    plan: Option<Arc<PropertyRename>>,
    usage: vault::bases::PropertyUsage,
    error: Option<String>,
    preparing: bool,
    writing: bool,
    confirm_archive: bool,
    scroll: ScrollHandle,
    limit: usize,
    usage_limit: usize,
}

fn dependency_lines(usage: &vault::bases::PropertyUsage) -> impl Iterator<Item = String> + '_ {
    usage
        .matches
        .iter()
        .map(|s| format!("Bases · {s}"))
        .chain(usage.searches.iter().map(|s| format!("Поиск · {s}")))
        .chain(
            usage
                .incomplete
                .iter()
                .map(|path| format!("Проверить вручную · {path}")),
        )
}

impl Batch {
    fn dependency_count(&self) -> usize {
        self.usage.matches.len() + self.usage.searches.len() + self.usage.incomplete.len()
    }
    fn impact_report(&self) -> Option<String> {
        let index = self.index?;
        let selected = self.plan.as_ref()?;
        if self.dependency_count() == 0 {
            return None;
        }
        let mut report = format!("{} → {}\n", self.source.keys[index].name, selected.target());
        for line in dependency_lines(&self.usage) {
            report.push_str(&line);
            report.push('\n');
        }
        if self.usage.omitted > 0 {
            report.push_str(&format!("За пределами отчёта · {}", self.usage.omitted));
        }
        Some(report)
    }
    fn sync_name(&mut self, cx: &App) {
        let current = self.input.read(cx).value();
        if self.draft_name != current.as_ref() {
            self.draft_name = current.to_string();
            self.reset_preview();
        }
    }

    fn reset_preview(&mut self) {
        self.review = Default::default();
        self.plan = None;
        self.usage = Default::default();
        self.generation = Arc::new(());
        self.preparing = false;
        self.error = None;
        self.limit = PAGE;
        self.usage_limit = PAGE;
        self.scroll = ScrollHandle::new();
    }
}
impl Desk {
    pub(super) fn begin_batch(
        &mut self,
        index: Option<usize>,
        target: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = self.catalog_owner(w);
        let p = &mut self.sidebar.catalog;
        if p.batch.is_some() || p.writing() || p.watch.is_none() {
            return;
        }
        let Some(Ok(source)) = &p.data else { return };
        let mut initial = String::new();
        let plan = if let Some(i) = index {
            initial = target.unwrap_or_else(|| source.keys[i].name.clone());
            None
        } else {
            let Some(recovery) = source.recovery.clone() else {
                return;
            };
            Some(Arc::new(recovery))
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Новое имя")
                .default_value(initial.clone())
        });
        cx.subscribe(
            &input,
            |s, q, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change)
                    && let Some(b) = &mut s.sidebar.catalog.batch
                    && b.input == q
                    && !b.writing
                    && b.index.is_some()
                {
                    b.sync_name(cx);
                    cx.notify();
                }
            },
        )
        .detach();
        p.batch_owner = owner;
        p.batch = Some(Batch {
            review: Default::default(),
            source: source.clone(),
            index,
            input: input.clone(),
            generation: Arc::new(()),
            draft_name: initial,
            plan,
            usage: Default::default(),
            error: None,
            preparing: false,
            writing: false,
            confirm_archive: false,
            scroll: ScrollHandle::new(),
            limit: PAGE,
            usage_limit: PAGE,
        });
        if index.is_some() {
            input.update(cx, |v, cx| v.focus(w, cx));
        }
        cx.notify();
    }

    pub(super) fn batch_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(b) = &self.sidebar.catalog.batch else {
            return false;
        };
        if !b.input.read(cx).focus_handle(cx).is_focused(w) {
            return false;
        }
        if b.input.read(cx).is_composing() {
            return true;
        }
        if matches!(e.keystroke.key.as_str(), "escape" | "enter") {
            if !e.is_held && !b.writing {
                if e.keystroke.key == "escape" {
                    self.sidebar.catalog.batch = None;
                    self.focus_catalog_source(w, cx);
                    cx.notify();
                } else if b.plan.is_none() {
                    self.preview_batch(cx);
                }
            }
            w.prevent_default();
            cx.stop_propagation();
        }
        true
    }

    fn preview_batch(&mut self, cx: &mut Context<Self>) {
        let Some(b) = &mut self.sidebar.catalog.batch else {
            return;
        };
        let Some(i) = b.index else { return };
        if b.preparing || b.writing || b.input.read(cx).is_composing() {
            return;
        }
        let target = b.input.read(cx).value().to_string();
        b.reset_preview();
        b.preparing = true;
        let id = Arc::downgrade(&b.generation);
        let cancel = id.clone();
        let v = self.v.clone();
        let source = b.source.clone();
        let task = cx.background_executor().spawn(async move {
            v.plan_property_rename(&source.keys[i], &target, || cancel.strong_count() == 0)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(b) = &mut s.sidebar.catalog.batch
                    && id.ptr_eq(&Arc::downgrade(&b.generation))
                {
                    b.preparing = false;
                    match result {
                        Ok((plan, usage)) => {
                            b.plan = Some(Arc::new(plan));
                            b.usage = usage;
                        }
                        Err(e) => b.error = Some(e),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn commit_batch(&mut self, plan: Arc<PropertyRename>, archive: bool, cx: &mut Context<Self>) {
        let Some(b) = &mut self.sidebar.catalog.batch else {
            return;
        };
        let undo = b.index.is_none();
        if b.writing
            || !self.workspace.properties
            || !b.plan.as_ref().is_some_and(|p| Arc::ptr_eq(p, &plan))
            || b.input.read(cx).is_composing()
            || (!undo && b.input.read(cx).value().as_ref() != plan.target())
        {
            return;
        }
        if archive && (!undo || !b.confirm_archive) {
            return;
        }
        if self.move_progress.is_some()
            || self.deleting.is_some()
            || self.rename.is_some()
            || self.review.is_some()
        {
            b.error = Some("Завершите текущую файловую операцию".into());
            cx.notify();
            return;
        }
        for tab in self.tabs.iter().chain(self.linked_sources.values()) {
            if !archive
                && plan.contains(&tab.n.path)
                && (tab.opening
                    || tab.conflict.is_some()
                    || tab.draft.is_some()
                    || self
                        .pending_save
                        .as_ref()
                        .is_some_and(|p| p.contains(tab.e.entity_id()))
                    || tab.e.read(cx).is_composing()
                    || tab.e.read(cx).value().as_ref() != tab.n.text)
            {
                b.error = Some(format!("Сначала проверьте и сохраните {}", tab.n.path));
                cx.notify();
                return;
            }
        }
        if !archive && let Err(error) = plan.update_types(&mut self.workspace.clone(), undo) {
            b.error = Some(error);
            cx.notify();
            return;
        }
        let job = b.review.token.clone();
        self.sidebar.catalog.outcome = Some((job.clone(), None));
        b.writing = true;
        b.error = None;
        let session = self.vault_session.clone();
        let v = self.v.clone();
        let worker = plan.clone();
        let task = cx.background_executor().spawn(async move {
            if archive {
                v.archive_property_rename(&worker)
            } else {
                v.apply_property_rename(&worker, undo)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if !Arc::ptr_eq(&session, &s.vault_session) {
                    return;
                }
                let p = &mut s.sidebar.catalog;
                if p.batch
                    .as_ref()
                    .and_then(|b| b.plan.as_ref())
                    .is_some_and(|active| Arc::ptr_eq(active, &plan))
                {
                    p.batch = None;
                }
                p.force = true;
                p.invalidate();
                let result = result.and_then(|()| {
                    if !archive {
                        plan.update_types(&mut s.workspace, undo)?;
                    }
                    Ok(())
                });
                if p.outcome.as_ref().is_some_and(|(id, _)| *id == job) {
                    p.outcome = Some((job, Some(result.clone())));
                }
                s.status = match result {
                    Ok(()) if archive => "Журнал архивирован. Заметки не изменены".into(),
                    Ok(()) if undo => "Восстановление свойств завершено".into(),
                    Ok(()) => format!("Свойство переименовано · файлов {}", plan.files().len()),
                    Err(e) => e,
                };
                for tab in s.tabs.iter().chain(s.linked_sources.values()) {
                    if plan.contains(&tab.n.path) {
                        s.sweep.pending.insert(tab.e.entity_id());
                    }
                }
                s.refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn batch_view(&self, b: &Batch, cx: &Context<Self>) -> (Div, Div, ScrollHandle) {
        let mut header = div().flex().flex_col().gap_1().px_2();
        let mut rows = div().flex().flex_col().gap_1().text_sm();
        if b.writing {
            return (header.child("Запись изменений…"), rows, b.scroll.clone());
        }
        let input = b.input.clone();
        header = header.child(
            div()
                .id("batch-cancel")
                .role(Role::Button)
                .cursor_pointer()
                .text_color(self.accent())
                .child("← Все свойства")
                .on_click(cx.listener(move |s, _, _, cx| {
                    if s.sidebar
                        .catalog
                        .batch
                        .as_ref()
                        .is_some_and(|b| b.input == input && !b.writing)
                    {
                        s.sidebar.catalog.batch = None;
                        cx.notify();
                    }
                })),
        );
        if let Some(i) = b.index {
            header = header
                .child(format!("Переименовать «{}»", b.source.keys[i].name))
                .child(Input::new(&b.input));
        } else {
            header = header
                .child("Незавершённое переименование")
                .child("Вернуть исходные имена в перечисленных заметках?");
        }
        if let Some(error) = &b.error {
            header = header.child(div().text_sm().child(error.clone()));
        }
        if b.preparing {
            header = header.child("Проверяю заметки, закладки и запросы…");
        } else if let Some(plan) = &b.plan {
            let undo = b.index.is_none();
            let action = plan.clone();
            header = header
                .child(div().text_xs().child(
                    "Только перечисленные заметки. Запросы и файлы Bases останутся без изменений.",
                ))
                .child(
                    div()
                        .id("apply-property-rename")
                        .role(Role::Button)
                        .cursor_pointer()
                        .text_color(self.accent())
                        .child(format!(
                            "{} · {}",
                            if undo {
                                "Восстановить"
                            } else {
                                "Переименовать"
                            },
                            plan.files().len()
                        ))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.commit_batch(action.clone(), false, cx)
                        })),
                );
            if let Some((old, kind)) = plan.setting() {
                let (from, to) = if undo {
                    (plan.target(), old)
                } else {
                    (old, plan.target())
                };
                header = header.child(div().text_xs().child(format!(
                    "Тип по умолчанию «{}» · {from} → {to}",
                    type_label(kind, self.appearance.language)
                )));
            }
            if !undo {
                let usage = &b.usage;
                if !usage.matches.is_empty()
                    || !usage.searches.is_empty()
                    || !usage.incomplete.is_empty()
                {
                    header = header.child(div().text_xs().child(format!(
                        "Bases · {}. Поиск · {}. Неполный разбор · {}",
                        usage.matches.len(),
                        usage.searches.len(),
                        usage.incomplete.len()
                    )));
                    rows = rows.child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Проверьте зависимые запросы"),
                    );
                    let selected = plan.clone();
                    rows = rows.child(
                        div()
                            .id("copy-property-impact")
                            .role(Role::Button)
                            .cursor_pointer()
                            .text_color(self.accent())
                            .child("Копировать отчёт о зависимостях")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let Some(b) = &s.sidebar.catalog.batch else {
                                    return;
                                };
                                if !b.plan.as_ref().is_some_and(|p| Arc::ptr_eq(p, &selected)) {
                                    return;
                                }
                                let Some(report) = b.impact_report() else {
                                    return;
                                };
                                cx.write_to_clipboard(ClipboardItem::new_string(report));
                                s.status = "Отчёт о зависимостях скопирован".into();
                                cx.notify();
                            })),
                    );
                    for line in dependency_lines(usage).take(b.usage_limit) {
                        let mut excerpt: String = line.chars().take(240).collect();
                        if excerpt.len() < line.len() {
                            excerpt.push('…');
                        }
                        rows = rows.child(div().text_xs().child(excerpt));
                    }
                    if b.usage_limit
                        < usage.matches.len() + usage.searches.len() + usage.incomplete.len()
                    {
                        rows = rows.child(
                            div()
                                .id("batch-more-usage")
                                .role(Role::Button)
                                .text_color(self.accent())
                                .cursor_pointer()
                                .child("Ещё зависимости")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    if let Some(b) = &mut s.sidebar.catalog.batch {
                                        b.usage_limit += PAGE;
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    if usage.omitted > 0 {
                        rows = rows.child(format!("За пределами отчёта · {}", usage.omitted));
                    }
                }
                rows = rows
                    .child(
                        div()
                            .text_xs()
                            .child("Область анализа — файлы .base, блоки base и query в сохранённых заметках, закладки поиска и графа."),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Изменения в заметках"),
                    );
            }
            if undo {
                let action = plan.clone();
                let confirm = b.confirm_archive;
                rows = rows.child(
                    div()
                        .id("archive-property-rename")
                        .role(Role::Button)
                        .cursor_pointer()
                        .text_color(self.accent())
                        .child(if confirm {
                            "Подтвердить архивирование без отката"
                        } else {
                            "Оставить файлы как есть…"
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if confirm {
                                s.commit_batch(action.clone(), true, cx);
                            } else if let Some(b) = &mut s.sidebar.catalog.batch
                                && b.plan.as_ref().is_some_and(|p| Arc::ptr_eq(p, &action))
                            {
                                b.confirm_archive = true;
                                cx.notify();
                            }
                        })),
                );
            }
            for (path, old, row) in plan.files().take(b.limit) {
                let (from, to) = if undo {
                    (plan.target(), old)
                } else {
                    (old, plan.target())
                };
                rows = rows.child(
                    div()
                        .py_1()
                        .child(format!("{path} · строка {}", row + 1))
                        .child(
                            div()
                                .text_color(self.accent())
                                .child(format!("{from} → {to}")),
                        ),
                );
            }
            if plan.files().len() > b.limit {
                rows = rows.child(
                    div()
                        .id("more-rename")
                        .cursor_pointer()
                        .child("Показать ещё")
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(b) = &mut s.sidebar.catalog.batch {
                                b.limit += PAGE;
                                cx.notify();
                            }
                        })),
                );
            }
        } else {
            header = header.child(
                div()
                    .id("preview-property-rename")
                    .role(Role::Button)
                    .cursor_pointer()
                    .text_color(self.accent())
                    .child("Предпросмотр")
                    .on_click(cx.listener(|s, _, _, cx| s.preview_batch(cx))),
            );
        }
        (header, rows, b.scroll.clone())
    }
}
