use super::*;
use vault::tags::RenamePlan;

pub(crate) struct TagEdit {
    pub(super) window: Option<WindowId>,
    pub(super) source: String,
    pub(super) moving: bool,
    pub(super) input: Entity<InputState>,
    pub(super) plan: Option<Arc<RenamePlan>>,
    pub(super) review: Option<Arc<vault::tags::CanvasReview>>,
    pub(super) reviewed: usize,
    pub(super) recovery: bool,
    pub(super) busy: bool,
    pub(crate) writing: bool,
    pub(super) error: String,
    generation: Arc<()>,
    offset: usize,
}

impl TagEdit {
    pub(super) fn confirm_page(
        &mut self,
        plan: &Arc<RenamePlan>,
        index: usize,
    ) -> Result<(), &'static str> {
        if self.busy
            || self.reviewed != index
            || !self.plan.as_ref().is_some_and(|p| Arc::ptr_eq(p, plan))
            || !self
                .review
                .as_ref()
                .is_some_and(|r| index < r.pages().len())
        {
            return Err("Refresh the Canvas review");
        }
        self.reviewed += 1;
        Ok(())
    }
    pub(super) fn target(&self, cx: &App) -> vault::Result<String> {
        let value = self.input.read(cx).value();
        let value = value.trim();
        if self.moving {
            vault::tags::nested_name(&self.source, (!value.is_empty()).then_some(value))
        } else {
            vault::tags::property_tag("tags", value)
                .map(str::to_owned)
                .ok_or_else(|| "Проверьте имя тега".into())
        }
    }
}

impl Desk {
    pub(super) fn begin_tag_edit(
        &mut self,
        window: Option<WindowId>,
        source: String,
        moving: bool,
        initial: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tag_edit.as_ref().is_some_and(|e| e.writing) || !self.workspace.tags {
            return;
        }
        let l = self.appearance.language;
        let pending = self.v.pending_tag_rename();
        let recovery = matches!(pending, Ok(Some(_)));
        let query = initial.unwrap_or_else(|| {
            if moving {
                source
                    .rsplit_once('/')
                    .map_or("", |(parent, _)| parent)
                    .to_owned()
            } else {
                source.clone()
            }
        });
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(query)
                .placeholder(if moving {
                    l.text(
                        "Родитель или пусто для корня",
                        "Parent or blank for top level",
                    )
                } else {
                    l.text("Новое имя тега", "New tag name")
                })
        });
        let error = match &pending {
            Err(e) => e.clone(),
            Ok(None) if source.is_empty() => l
                .text("Нет прерванных операций", "No interrupted operations")
                .into(),
            _ => String::new(),
        };
        let plan = pending.ok().flatten().map(Arc::new);
        self.tag_edit = Some(TagEdit {
            window,
            source,
            moving,
            input: input.clone(),
            plan,
            review: None,
            reviewed: 0,
            recovery,
            error,
            busy: false,
            writing: false,
            generation: Arc::default(),
            offset: 0,
        });
        cx.subscribe(
            &input,
            |s, q, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change)
                    && let Some(edit) = s
                        .tag_edit
                        .as_mut()
                        .filter(|e| e.input == q && !e.writing && !e.recovery)
                {
                    edit.generation = Arc::default();
                    edit.plan = None;
                    edit.review = None;
                    edit.reviewed = 0;
                    edit.busy = false;
                    edit.error.clear();
                    cx.notify();
                }
            },
        )
        .detach();
        if recovery {
            self.load_tag_review(cx);
        }
        if !recovery && self.tag_edit.as_ref().is_some_and(|e| !e.source.is_empty()) {
            input.update(cx, |field, cx| {
                field.focus(w, cx);
                field.select_all(w, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn preview_tag_edit(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.tag_edit.as_mut() else {
            return;
        };
        if e.recovery || e.busy || e.input.read(cx).is_composing() || e.source.is_empty() {
            return;
        }
        let target = match e.target(cx) {
            Ok(name) => name,
            Err(error) => {
                e.error = error;
                cx.notify();
                return;
            }
        };
        e.plan = None;
        e.review = None;
        e.reviewed = 0;
        e.offset = 0;
        e.error.clear();
        e.busy = true;
        e.generation = Arc::default();
        let id = Arc::downgrade(&e.generation);
        let cancel = id.clone();
        let from = e.source.clone();
        let vault = self.v.clone();
        let task = cx.background_executor().spawn(async move {
            vault.plan_tag_rename(&from, &target, || cancel.strong_count() == 0)
        });
        cx.spawn(async move |desk, cx| {
            let result = task.await;
            let _ = desk.update(cx, |s, cx| {
                let Some(e) = s
                    .tag_edit
                    .as_mut()
                    .filter(|e| id.ptr_eq(&Arc::downgrade(&e.generation)))
                else {
                    return;
                };
                e.busy = false;
                match result {
                    Ok(plan) => {
                        e.plan = Some(Arc::new(plan));
                        s.load_tag_review(cx);
                    }
                    Err(err) => e.error = err,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load_tag_review(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.tag_edit.as_mut() else {
            return;
        };
        e.review = None;
        e.reviewed = 0;
        let Some(plan) = e.plan.clone() else { return };
        e.busy = true;
        let vault = self.v.clone();
        let worker = plan.clone();
        let task = cx
            .background_executor()
            .spawn(async move { vault.review_tag_canvases(&worker) });
        cx.spawn(async move |desk, cx| {
            let result = task.await;
            let _ = desk.update(cx, |s, cx| {
                if let Some(e) = s
                    .tag_edit
                    .as_mut()
                    .filter(|e| e.plan.as_ref().is_some_and(|p| Arc::ptr_eq(p, &plan)))
                {
                    e.busy = false;
                    match result {
                        Ok(review) => e.review = Some(Arc::new(review)),
                        Err(err) => e.error = err,
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn commit_tag_edit(
        &mut self,
        plan: Arc<RenamePlan>,
        merge: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.workspace.tags
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || self.sidebar.catalog.writing()
            || cx.has_active_drag()
        {
            return Err("Finish the current operation first");
        }
        let pending = |desk: &Self| desk.canvas_changes_pending(|path| plan.contains(path), cx);
        if !plan.canvases().is_empty()
            && (pending(self)
                || self
                    .files_out
                    .iter()
                    .any(|(_, link)| pending(link.view.read(cx))))
        {
            return Err("Finish editing the affected Canvas first");
        }
        let e = self.tag_edit.as_mut().ok_or("Tag form closed")?;
        let review = e.review.clone().ok_or("Wait for the Canvas review")?;
        let reviewed = e.reviewed;
        if reviewed != review.pages().len() {
            return Err("Review all unknown Canvas fields first");
        }
        if e.busy
            || e.input.read(cx).is_composing()
            || !e.plan.as_ref().is_some_and(|p| Arc::ptr_eq(p, &plan))
            || (!e.recovery
                && (e.target(cx).as_deref() != Ok(plan.target()) || (plan.merging() && !merge)))
        {
            return Err("Refresh the tag preview and confirm any merge");
        }
        for t in self.tabs.iter().chain(self.linked_sources.values()) {
            if plan.contains(&t.n.path)
                && (t.opening
                    || t.conflict.is_some()
                    || t.draft.is_some()
                    || self
                        .pending_save
                        .as_ref()
                        .is_some_and(|p| p.contains(t.e.entity_id()))
                    || t.e.read(cx).is_composing()
                    || t.e.read(cx).value().as_ref() != t.n.text)
            {
                return Err("Save the affected notes and resolve conflicts first");
            }
        }
        e.error.clear();
        e.busy = true;
        e.writing = true;
        let recovery = e.recovery;
        let session = self.vault_session.clone();
        let vault = self.v.clone();
        let worker = plan.clone();
        let task = cx.background_executor().spawn(async move {
            if recovery {
                vault.recover_tag_rename(&worker, &review, reviewed)
            } else {
                vault.apply_tag_rename(&worker, merge, &review, reviewed)
            }
        });
        cx.spawn(async move |desk, cx| {
            let result = task.await;
            let _ = desk.update(cx, |s, cx| {
                if !Arc::ptr_eq(&session, &s.vault_session) {
                    return;
                }
                let l = s.appearance.language;
                match result {
                    Ok(()) => {
                        s.tag_edit = None;
                        s.status = format!(
                            "{} · {}",
                            if recovery {
                                l.text("Теги восстановлены", "Tags restored")
                            } else {
                                l.text("Теги обновлены", "Tags updated")
                            },
                            plan.files().len()
                        );
                    }
                    Err(error) => {
                        s.status = error.clone();
                        if let Some(e) = s.tag_edit.as_mut() {
                            e.writing = false;
                            e.busy = false;
                            e.error = error;
                            e.plan = s.v.pending_tag_rename().ok().flatten().map(Arc::new);
                            e.offset = 0;
                            e.recovery = e.plan.is_some();
                            s.load_tag_review(cx);
                        }
                    }
                }
                for tab in s.tabs.iter().chain(s.linked_sources.values()) {
                    if plan.contains(&tab.n.path) {
                        s.sweep.pending.insert(tab.e.entity_id());
                    }
                }
                // A failed batch may also have written files before rollback.
                // Force a new read even when the size and timestamp did not change.
                let paths = plan.files().map(|(path, _, _)| path.to_owned()).collect();
                s.after_notes_changed(paths, cx);
                s.scan_tags(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        Ok(())
    }
}

#[derive(Clone)]
struct DragTag {
    target: menu::Target,
    name: String,
}
impl Render for DragTag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .px_2()
            .py_1()
            .bg(rgb(0x474266))
            .text_color(rgb(0xffffff))
            .child(format!("#{}", self.name))
    }
}

impl Desk {
    pub(super) fn tag_drop_row(
        &self,
        row: Stateful<Div>,
        target: menu::Target,
        name: &str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let drag = DragTag {
            target: target.clone(),
            name: name.into(),
        };
        let parent = name.to_owned();
        let accent = self.accent();
        row.on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            .drag_over::<DragTag>(move |div, _, _, _| div.border_1().border_color(accent))
            .on_drop(cx.listener(move |s, src: &DragTag, w, cx| {
                if src.target.desk.entity_id() != target.desk.entity_id()
                    || !s.tag_current(target.window, &target.stamp)
                    || !s.tag_current(src.target.window, &src.target.stamp)
                    || s.mcp_dialog_open()
                    || s.jump_busy(cx)
                    || src.name == parent
                {
                    return;
                }
                s.begin_tag_edit(
                    target.window,
                    src.name.clone(),
                    true,
                    Some(parent.clone()),
                    w,
                    cx,
                );
                s.preview_tag_edit(cx);
            }))
    }

    pub(super) fn tag_edit_controls(&self, window: Option<WindowId>, cx: &Context<Self>) -> Div {
        let l = self.appearance.language;
        let mut box_ = div().px_2().flex().flex_col().gap_1().text_sm();
        let Some(e) = self.tag_edit.as_ref().filter(|e| e.window == window) else {
            return box_.child(
                div()
                    .id("tag-recover")
                    .text_xs()
                    .cursor_pointer()
                    .child(l.text("Восстановление тегов…", "Tag recovery…"))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.begin_tag_edit(window, String::new(), false, None, w, cx);
                    })),
            );
        };
        let id = e.input.entity_id();
        if !e.writing && !e.recovery && !e.source.is_empty() {
            box_ = box_
                .child(format!(
                    "{} #{}",
                    if e.moving {
                        l.text("Переместить", "Move")
                    } else {
                        l.text("Переименовать", "Rename")
                    },
                    e.source
                ))
                .child(Input::new(&e.input).cleanable(true));
            if e.moving {
                box_ = box_.child(
                    div()
                        .id("tag-root")
                        .cursor_pointer()
                        .child(l.text("В корень", "Top level"))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(q) = s
                                .tag_edit
                                .as_ref()
                                .filter(|e| e.input.entity_id() == id && !e.busy)
                                .map(|e| e.input.clone())
                            {
                                q.update(cx, |field, cx| field.set_value("", w, cx));
                            }
                        })),
                );
            }
        }
        let mut buttons = div().flex().flex_wrap().gap_2();
        if let Some(plan) = &e.plan {
            let count: usize = plan.files().map(|(_, _, n)| n).sum();
            box_ = box_.child(format!(
                "#{} → #{} · {} {} · {} {}",
                plan.source(),
                plan.target(),
                plan.files().len(),
                l.text("файлов", "files"),
                count,
                l.text("вхождений", "occurrences")
            ));
            if !e.recovery && !self.workspace.search.excluded.is_empty() {
                box_ = box_.child(l.text(
                    "Включены заметки, исключённые из поиска",
                    "Includes notes excluded from search",
                ));
            }
            if let Some(review) = &e.review {
                let index = e.reviewed;
                if let Some((path, text)) = review.pages().get(index) {
                    let stamp = plan.clone();
                    box_ = box_
                        .child(format!(
                            "{} · {path} · {}/{}",
                            l.text("Неизвестные поля Canvas", "Unknown Canvas fields"),
                            index + 1,
                            review.pages().len()
                        ))
                        .child(
                            div()
                                .id(("tag-fields", index))
                                .max_h(px(150.))
                                .overflow_y_scroll()
                                .child(text.clone()),
                        )
                        .child(
                            div()
                                .id("review-tag-fields")
                                .cursor_pointer()
                                .child(l.text("Проверено · Далее", "Reviewed · Next"))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(e) = s.tag_edit.as_mut() {
                                        let _ = e.confirm_page(&stamp, index);
                                        cx.notify();
                                    }
                                })),
                        );
                }
            }
            if plan.merging() && !e.recovery {
                box_ = box_.child(l.text(
                    "Ветка назначения уже существует",
                    "The destination branch already exists",
                ));
            }
            let mut list = div()
                .id("tag-review")
                .max_h(px(124.))
                .overflow_y_scroll()
                .text_xs();
            const PAGE: usize = 50;
            let total = plan.files().len();
            for (path, row, n) in plan.files().skip(e.offset).take(PAGE) {
                list = list.child(div().child(format!("{path} · {} × {n}", row + 1)));
            }
            if total > PAGE {
                let mut nav = div().flex().gap_2().child(format!(
                    "{}–{} / {total}",
                    e.offset + 1,
                    (e.offset + PAGE).min(total)
                ));
                for (key, label, next) in [
                    ("tag-prev", "←", e.offset.checked_sub(PAGE)),
                    (
                        "tag-next",
                        "→",
                        (e.offset + PAGE < total).then_some(e.offset + PAGE),
                    ),
                ] {
                    if let Some(offset) = next {
                        let stamp = plan.clone();
                        nav = nav.child(div().id(key).cursor_pointer().child(label).on_click(
                            cx.listener(move |s, _, _, cx| {
                                if let Some(e) = s.tag_edit.as_mut().filter(|e| {
                                    e.plan.as_ref().is_some_and(|p| Arc::ptr_eq(p, &stamp))
                                }) {
                                    e.offset = offset;
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                }
                box_ = box_.child(nav);
            }
            box_ = box_.child(list);
            if !e.busy
                && e.review
                    .as_ref()
                    .is_some_and(|r| e.reviewed == r.pages().len())
            {
                let plan = plan.clone();
                let label = if e.recovery {
                    l.text("Восстановить", "Recover")
                } else if plan.merging() {
                    l.text("Объединить", "Merge")
                } else {
                    l.text("Применить", "Apply")
                };
                buttons = buttons.child(
                    div()
                        .id("apply-tag")
                        .cursor_pointer()
                        .text_color(self.accent())
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Err(message) =
                                s.commit_tag_edit(plan.clone(), plan.merging(), cx)
                                && let Some(e) =
                                    s.tag_edit.as_mut().filter(|e| e.input.entity_id() == id)
                            {
                                e.error = message.into();
                                cx.notify();
                            }
                        })),
                );
            }
        } else if !e.busy && !e.source.is_empty() {
            buttons = buttons.child(
                div()
                    .id("preview-tag")
                    .cursor_pointer()
                    .text_color(self.accent())
                    .child(l.text("Предпросмотр", "Preview"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.tag_edit
                            .as_ref()
                            .is_some_and(|e| e.input.entity_id() == id)
                        {
                            s.preview_tag_edit(cx);
                        }
                    })),
            );
        }
        if e.busy {
            box_ = box_.child(l.text("Обработка…", "Working…"));
        }
        if !e.error.is_empty() {
            box_ = box_.child(e.error.clone());
        }
        if !e.writing {
            buttons = buttons.child(
                div()
                    .id("cancel-tag")
                    .cursor_pointer()
                    .child(l.text("Отмена", "Cancel"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.tag_edit
                            .as_ref()
                            .is_some_and(|e| e.input.entity_id() == id && !e.writing)
                        {
                            s.tag_edit = None;
                            cx.notify();
                        }
                    })),
            );
        }
        box_.child(buttons)
    }
}
