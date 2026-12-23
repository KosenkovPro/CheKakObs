use super::*;
#[derive(Default)]
pub(super) struct State {
    pub(super) plain: bool,
    pub(super) outgoing: bool,
    pub(super) pin: Option<EntityId>,
    pub(super) outline_pin: Option<EntityId>,
    pub(super) property_pin: Option<EntityId>,
    pub(super) cache: Option<(String, Vec<vault::Outgoing>)>,
    pub(super) page: usize,
    pub(super) history_scroll: UniformListScrollHandle,
    pub(super) history_request: Option<Arc<()>>,
    history_error: Option<String>,
    pub(super) interrupted: Option<String>,
    pub(super) cleanup: Option<Arc<vault::HistoryPlan>>,
}
const PAGE: usize = 100;
pub(super) fn command(tab: RightTab) -> Cmd {
    use RightTab::*;
    match tab {
        Properties => Cmd::Properties,
        Outline => Cmd::Outline,
        Backlinks => Cmd::Backlinks,
        Outgoing => Cmd::Outgoing,
        Mentions => Cmd::Unlinked,
        Tags => Cmd::Tags,
        Footnotes => Cmd::Footnotes,
        History => Cmd::History,
    }
}
impl Desk {
    pub(super) fn sidebar_visible(&self) -> bool {
        self.right && self.graph.is_none() && (!self.special_view() || self.empty_index().is_some())
    }

    pub(super) fn sidebar_without_note(&self) -> bool {
        self.empty_index().is_some() || self.tabs.is_empty()
    }

    pub(super) fn supports_view_command(&self, c: &Cmd) -> bool {
        !self.special_view()
            || matches!(
                c,
                Cmd::SelectLinked(_) | Cmd::CloseLinked(_) | Cmd::DocumentMention(_, _)
            )
            || Self::board_command(c)
            || (self.split.is_some() && matches!(c, Cmd::RotateGroups | Cmd::NextGroup))
            || (matches!(c, Cmd::Menu) && self.active_file_path().is_some())
            || (matches!(c, Cmd::Spread(_)) && self.active_file_path().is_some())
            || (matches!(c, Cmd::Stack | Cmd::Split(_) | Cmd::Popout) && self.web.active.is_none())
            || (self.split.is_some()
                && self.web.active.is_none()
                && matches!(
                    c,
                    Cmd::GroupTab(_)
                        | Cmd::SwitchGroup
                        | Cmd::OtherRead
                        | Cmd::MergeGroups
                        | Cmd::NewOtherTab
                        | Cmd::CloseOtherTab
                ))
            || (self.empty_index().is_some()
                && match c {
                    Cmd::PinPanel(kind) => self.pinned_index(*kind).is_some(),
                    Cmd::AddPanelProperty(_) => self.pinned_index(RightTab::Properties).is_some(),
                    _ => false,
                })
            || (self.empty_index().is_some()
                && matches!(c, Cmd::PinLinks | Cmd::LinkPage(_) | Cmd::Mention(_))
                && self.link_tab().is_some())
            || (self.empty_index().is_some()
                && matches!(
                    c,
                    Cmd::ToWindow(_)
                        | Cmd::Popout
                        | Cmd::Menu
                        | Cmd::NewOtherTab
                        | Cmd::SwitchGroup
                        | Cmd::GroupTab(_)
                        | Cmd::MergeGroups
                        | Cmd::OtherRead
                        | Cmd::CloseOtherTab
                        | Cmd::Split(_)
                        | Cmd::ToggleRight
                        | Cmd::Tags
                        | Cmd::Outline
                        | Cmd::Properties
                        | Cmd::Backlinks
                        | Cmd::Unlinked
                        | Cmd::Outgoing
                        | Cmd::Footnotes
                        | Cmd::History
                ))
    }

    pub(super) fn right_tab(&self) -> RightTab {
        use RightTab::*;
        if self.tags.is_some() {
            Tags
        } else if self.outline_panel.is_some() {
            Outline
        } else if self.footnote_panel {
            Footnotes
        } else if self.history.is_some() {
            History
        } else if self.backlinks.is_some() {
            if self.sidebar.plain {
                Mentions
            } else {
                Backlinks
            }
        } else if self.workspace.outgoing && (self.sidebar.outgoing || !self.workspace.properties) {
            Outgoing
        } else {
            Properties
        }
    }
    fn pinned_index(&self, kind: RightTab) -> Option<usize> {
        let id = match kind {
            RightTab::Outline => self.sidebar.outline_pin,
            RightTab::Properties => self.sidebar.property_pin,
            RightTab::Backlinks | RightTab::Outgoing | RightTab::Mentions => self.sidebar.pin,
            _ => None,
        }?;
        self.tabs.iter().position(|t| t.e.entity_id() == id)
    }
    pub(super) fn panel_index(&self, kind: RightTab) -> Option<usize> {
        self.pinned_index(kind).or_else(|| {
            (!self.sidebar_without_note() && self.active < self.tabs.len()).then_some(self.active)
        })
    }
    pub(super) fn panel_path(&self, kind: RightTab) -> Option<String> {
        Some(self.tabs[self.pinned_index(kind)?].n.path.clone())
    }
    pub(super) fn pinned_path(&self) -> Option<String> {
        self.panel_path(RightTab::Backlinks)
    }
    pub(super) fn link_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.panel_index(RightTab::Backlinks)?)
    }
    pub(super) fn toggle_panel_pin(&mut self, kind: RightTab) {
        let id = if self.pinned_index(kind).is_some() {
            None
        } else {
            self.panel_index(kind).map(|i| self.tabs[i].e.entity_id())
        };
        match kind {
            RightTab::Outline => self.sidebar.outline_pin = id,
            RightTab::Properties => self.sidebar.property_pin = id,
            RightTab::Backlinks | RightTab::Outgoing | RightTab::Mentions => self.sidebar.pin = id,
            _ => {}
        }
    }
    pub(super) fn focus_sidebar_note(
        &mut self,
        kind: RightTab,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.picker.is_some()
            || !self.sidebar_visible()
            || self.right_tab() != kind
        {
            return false;
        }
        let Some(i) = self.panel_index(kind) else {
            return false;
        };
        let t = &self.tabs[i];
        if t.e.entity_id() != id
            || t.opening
            || t.conflict.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return false;
        }
        if self.sidebar_without_note()
            || self.active != i
            || self
                .split
                .as_ref()
                .is_some_and(|p| !p.state.current.contains(&t.n.path))
        {
            let path = t.n.path.clone();
            if !self.sync(w, cx) {
                return false;
            }
            self.visit_panel_note(path, w, cx);
        }
        !self.special_view()
            && self.tabs.get(self.active).is_some_and(|t| {
                t.e.entity_id() == id
                    && self
                        .split
                        .as_ref()
                        .is_none_or(|p| p.state.current.contains(&t.n.path))
            })
    }
    pub(super) fn update_outgoing(&mut self) {
        for slot in [
            &mut self.sidebar.pin,
            &mut self.sidebar.outline_pin,
            &mut self.sidebar.property_pin,
        ] {
            if slot.is_some_and(|id| !self.tabs.iter().any(|t| t.e.entity_id() == id)) {
                *slot = None;
            }
        }
        if !self.sidebar_visible() || self.right_tab() != RightTab::Outgoing {
            return;
        }
        if let Some(t) = self.link_tab()
            && self
                .sidebar
                .cache
                .as_ref()
                .is_none_or(|(rev, _)| rev != &t.n.rev)
        {
            self.sidebar.cache = Some((t.n.rev.clone(), vault::outgoing(&t.n.text)));
            self.sidebar.page = 0;
        }
    }
    pub(super) fn load_history(&mut self, full: bool, cx: &mut Context<Self>) {
        self.sidebar.history_request = None;
        self.sidebar.history_error = None;
        self.sidebar.interrupted = None;
        self.sidebar.cleanup = None;
        self.sidebar.history_scroll = Default::default();
        let full = full && self.workspace.recovery_enabled;
        self.history = full.then(Vec::new);
        let Some(i) = self.panel_index(RightTab::History) else {
            return;
        };
        let path = self.tabs[i].n.path.clone();
        let editor = self.tabs[i].e.entity_id();
        let query = if full {
            vault::HistoryQuery::All
        } else {
            vault::HistoryQuery::FirstDraft
        };
        // Only the active view owns this request. A replaced task cannot publish
        // even after an A -> B -> A switch or a reload of the same vault.
        let token = Arc::new(());
        let request = Arc::downgrade(&token);
        self.sidebar.history_request = Some(token);
        let cancel = request.clone();
        let v = self.v.clone();
        let target = path.clone();
        let job = cx
            .background_executor()
            .spawn(async move { v.history_state(&target, query, || cancel.strong_count() == 0) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                if request.strong_count() == 0 {
                    return;
                }
                s.sidebar.history_request = None;
                if full != s.history.is_some()
                    || s.sidebar_without_note()
                    || !s
                        .tabs
                        .get(s.active)
                        .is_some_and(|t| t.e.entity_id() == editor && t.n.path == path)
                {
                    return;
                }
                match result {
                    Ok((items, pending)) => {
                        if full && pending {
                            s.sidebar.interrupted = Some(path.clone());
                        }
                        if s.status == path && items.iter().any(|item| item.draft) {
                            s.status.push_str(if s.workspace.recovery_enabled {
                                " · Есть черновик в истории"
                            } else {
                                " · Есть черновик в разделе «Черновики хранилища»"
                            });
                        } else if !full {
                            return;
                        }
                        if full {
                            s.history = Some(items)
                        }
                    }
                    Err(error) if full => s.sidebar.history_error = Some(error),
                    Err(_) => return,
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn sidebar_view(&self, width: Pixels, cx: &Context<Self>) -> Stateful<Div> {
        use RightTab::*;
        let kind = self.right_tab();
        let frame = div()
            .id("sidebar")
            .w(width)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(self.panel());
        if !self.sidebar_visible() {
            return frame;
        }
        let mut header = div().flex().w_full().h(px(40.)).flex_none().items_center();
        for (tab, icon, label) in [
            (Properties, Icon::Settings, "Свойства"),
            (Outline, Icon::Outline, "Структура"),
            (Backlinks, Icon::Incoming, "Обратные ссылки"),
            (Outgoing, Icon::Outgoing, "Исходящие ссылки"),
            (Mentions, Icon::Mention, "Без ссылки"),
            (Tags, Icon::Tag, "Теги"),
            (Footnotes, Icon::Footnote, "Сноски"),
            (History, Icon::Clock, "История версий"),
        ] {
            if !self.enabled(&command(tab)) {
                continue;
            }
            let hover = self.selected();
            header = header.child(
                div()
                    .id(("sidebar-tab", tab as usize))
                    .flex_1()
                    .min_w_0()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .rounded_sm()
                    .when(kind == tab, |e| {
                        e.bg(hover).border_b_2().border_color(self.accent())
                    })
                    .hover(move |e| e.bg(hover))
                    .child(self.glyph(icon, 16.))
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.right_tab() != tab {
                            s.action(command(tab), w, cx)
                        }
                    })),
            );
        }
        let mut right = div()
            .id(("sidebar-body", kind as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2();
        let mut frame = frame.child(header);
        if kind == Properties && !self.workspace.properties {
            return frame.child(right.child("Выберите доступную панель"));
        }
        let document = self.panel_index(kind).and_then(|i| self.tabs.get(i));
        if document.is_none() && kind != Tags {
            let label = match kind {
                Properties => "Свойства",
                Outline => "Структура",
                Backlinks => "Обратные ссылки",
                Outgoing => "Исходящие ссылки",
                Mentions => "Упоминания без ссылки",
                Footnotes => "Сноски",
                History => "История версий",
                Tags => unreachable!(),
            };
            return frame.child(
                right
                    .child(div().py_2().text_xs().child(label.to_uppercase()))
                    .child("Откройте заметку"),
            );
        }
        if matches!(kind, Backlinks | Outgoing | Mentions | Outline | Properties)
            && let Some(t) = document
        {
            let pinned = self.pinned_index(kind).is_some();
            frame = frame.child(
                div()
                    .px_2()
                    .text_xs()
                    .child(div().truncate().child(t.n.path.clone()))
                    .child(
                        self.btn(
                            19,
                            if pinned {
                                "Открепить"
                            } else {
                                "Закрепить"
                            }
                            .into(),
                            if matches!(kind, Outline | Properties) {
                                Cmd::PinPanel(kind)
                            } else {
                                Cmd::PinLinks
                            },
                            cx,
                        ),
                    ),
            );
        }
        if let Some(tags) = &self.tags {
            right = right.child(self.tag_view(tags, cx));
        } else if let Some(t) = document {
            if let Some(input) = &self.outline_panel {
                let motion = t.outline.motion.clone();
                frame = frame.child(self.outline_header(t, input, cx));
                let scroll = t.outline.list_scroll().clone();
                let owner = t.e.entity_id();
                right = right
                    .track_scroll(&scroll)
                    .on_drag_move::<outline::DragHeading>(move |event, w, cx| {
                        if event.bounds.contains(&event.event.position)
                            && outline::dragging(owner, w, cx)
                        {
                            motion.start(&scroll, drag_scroll::Axis::Outline(owner), w)
                        }
                    })
                    .child(self.outline_view(t, cx));
            } else if self.footnote_panel {
                right = right.child(self.footnote_view(t, cx));
            } else if let Some(p) = &self.backlinks {
                right = right.child(self.mentions_view(None, p, cx));
            } else if let Some(items) = &self.history {
                if self.sidebar.history_request.is_some() {
                    return frame.child(right.child("Загрузка истории…"));
                }
                if let Some(plan) = &self.sidebar.cleanup
                    && plan.path() == t.n.path
                {
                    let count = plan.entries().len();
                    let mut controls = div().flex().flex_wrap().child(self.btn(
                        19995,
                        "Отмена".into(),
                        Cmd::CancelExpiry,
                        cx,
                    ));
                    let text = if count == 0 {
                        "Нет старых версий для удаления".to_owned()
                    } else {
                        controls = controls.child(div().rounded_md().bg(rgba(0xe0526238)).child(
                            self.btn(
                                19996,
                                format!("Удалить · {count}"),
                                Cmd::ApplyExpiry(plan.clone()),
                                cx,
                            ),
                        ));
                        format!(
                            "Безвозвратно удалить версии старше {}? Всего {} Б. Последняя версия и черновики останутся.",
                            plan.retention().label(),
                            plan.bytes()
                        )
                    };
                    let entries = plan.clone();
                    return frame
                        .child(
                            div()
                                .px_2()
                                .truncate()
                                .child(format!("Очистка · {}", t.n.path)),
                        )
                        .child(div().p_2().text_sm().child(text))
                        .child(controls)
                        .child(
                            uniform_list(
                                "history-cleanup",
                                count,
                                cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                                    range
                                        .filter_map(|i| {
                                            let item = entries.entries().get(i)?;
                                            Some(div().h(px(38.)).w_full().overflow_hidden().child(
                                                s.btn(
                                                    20000 + i,
                                                    format!(
                                                        "{} · {} Б",
                                                        item.local_time(),
                                                        item.bytes
                                                    ),
                                                    Cmd::Inspect(item.clone()),
                                                    cx,
                                                ),
                                            ))
                                        })
                                        .collect::<Vec<_>>()
                                }),
                            )
                            .flex_1()
                            .min_h_0()
                            .w_full(),
                        );
                }
                let mut toolbar = div().flex().flex_wrap().items_center().child(self.btn(
                    19990,
                    "Обновить".into(),
                    Cmd::ReloadHistory,
                    cx,
                ));
                if let Some(error) = &self.sidebar.history_error {
                    return frame.child(toolbar).child(right.child(error.clone()));
                }
                let interrupted = self.sidebar.interrupted.as_ref() == Some(&t.n.path);
                if interrupted {
                    frame=frame.child(div().p_2().text_sm().child("Очистка не завершена. Можно вернуть снимки в историю, не меняя заметку.")
                        .child(self.btn(19997,"Вернуть снимки".into(),Cmd::RecoverExpiry(t.n.path.clone()),cx)));
                }
                if items.len() > 1 {
                    toolbar = toolbar
                        .child(self.btn(19991, "↑ Новые".into(), Cmd::HistoryEdge(false), cx))
                        .child(self.btn(19992, "↓ Старые".into(), Cmd::HistoryEdge(true), cx));
                }
                frame = frame
                    .child(div().px_3().py_1().truncate().child(format!(
                        "Версий · {} · {}",
                        items.len(),
                        t.n.path
                    )))
                    .child(toolbar)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .child(self.btn(
                                19993,
                                format!("Срок · {}", self.workspace.retention.label()),
                                Cmd::HistoryPeriod,
                                cx,
                            ))
                            .when(
                                !interrupted
                                    && self.workspace.retention != vault::Retention::Unlimited
                                    && !items.is_empty(),
                                |d| {
                                    d.child(self.btn(
                                        19994,
                                        "Очистить…".into(),
                                        Cmd::PreviewExpiry,
                                        cx,
                                    ))
                                },
                            ),
                    );
                if items.is_empty() {
                    return frame.child(right.child("Нет снимков"));
                }
                return frame.child(
                    uniform_list(
                        "note-history",
                        items.len(),
                        cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                            let Some(items) = &s.history else {
                                return Vec::new();
                            };
                            range
                                .filter_map(|i| {
                                    let item = items.get(i)?;
                                    let kind = if item.draft {
                                        "Черновик"
                                    } else {
                                        "Версия"
                                    };
                                    let label = format!(
                                        "{} · {kind} · {} Б",
                                        item.local_time(),
                                        item.bytes
                                    );
                                    Some(div().h(px(38.)).w_full().overflow_hidden().child(s.btn(
                                        20000 + i,
                                        label,
                                        Cmd::Inspect(item.clone()),
                                        cx,
                                    )))
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.sidebar.history_scroll)
                    .flex_1()
                    .min_h_0()
                    .w_full(),
                );
            } else if kind == Outgoing {
                right = right.child(div().text_xs().py_2().child("ИСХОДЯЩИЕ ССЫЛКИ"));
                if let Some((_, rows)) = &self.sidebar.cache
                    && let Some(source) = self.link_tab()
                {
                    if rows.is_empty() {
                        right = right.child("Нет ссылок");
                    }
                    let start = self.sidebar.page;
                    if start > 0 {
                        right = right.child(self.btn(
                            9999,
                            "← Назад".into(),
                            Cmd::LinkPage(start - PAGE),
                            cx,
                        ));
                    }
                    for (i, row) in rows.iter().skip(start).take(PAGE).enumerate() {
                        let label = if row.count > 1 {
                            format!("{} · {}", row.label, row.count)
                        } else {
                            row.label.clone()
                        };
                        right = right.child(self.btn(
                            10000 + i,
                            label,
                            Cmd::Link(source.n.path.clone(), row.target.clone()),
                            cx,
                        ));
                    }
                    if rows.len() > start + PAGE {
                        right = right.child(self.btn(
                            10100,
                            "Далее →".into(),
                            Cmd::LinkPage(start + PAGE),
                            cx,
                        ));
                    }
                }
            } else {
                right = right.child(self.properties_view(t, cx));
            }
        } else {
            right = right.child("Откройте заметку");
        }
        frame.child(right)
    }
}

impl Desk {
    pub(super) fn preview_expiry(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.panel_index(RightTab::History) else {
            return;
        };
        if self.history.is_none() || self.sidebar.history_request.is_some() {
            return;
        }
        let path = self.tabs[i].n.path.clone();
        let policy = self.workspace.retention;
        let v = self.v.clone();
        let token = Arc::new(());
        let request = Arc::downgrade(&token);
        self.sidebar.history_request = Some(token);
        let job = cx
            .background_executor()
            .spawn(async move { v.plan_history_cleanup(&path, policy) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                if request.strong_count() == 0 {
                    return;
                }
                s.sidebar.history_request = None;
                if s.history.is_some() && s.workspace.retention == policy {
                    match result {
                        Ok(plan) => s.sidebar.cleanup = Some(Arc::new(plan)),
                        Err(e) => s.sidebar.history_error = Some(e),
                    }
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn apply_expiry(&mut self, plan: Arc<vault::HistoryPlan>, cx: &mut Context<Self>) {
        let Some(i) = self.panel_index(RightTab::History) else {
            return;
        };
        if self.history.is_none()
            || !self.sidebar_visible()
            || self.right_tab() != RightTab::History
            || self.tabs[i].n.path != plan.path()
            || self.workspace.retention != plan.retention()
            || !self
                .sidebar
                .cleanup
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, &plan))
            || plan.entries().is_empty()
        {
            return;
        }
        if self.tabs[i].conflict.is_some()
            || self.tabs[i].e.read(cx).is_composing()
            || !self.finish_periodic(cx)
        {
            self.status = "Сначала завершите ввод и разрешите конфликты".into();
            return;
        }
        self.sidebar.cleanup = None;
        self.history_job(
            "Очистка истории версий…",
            move |v| {
                v.apply_history_cleanup(&plan)
                    .map(|count| format!("Удалено старых версий · {count}"))
            },
            cx,
        );
    }
    pub(super) fn recover_expiry(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.sidebar_visible()
            || self.right_tab() != RightTab::History
            || self.sidebar.interrupted.as_ref() != Some(&path)
            || self
                .panel_index(RightTab::History)
                .is_none_or(|i| self.tabs[i].n.path != path)
            || !self.finish_periodic(cx)
        {
            return;
        }
        self.history_job(
            "Восстановление истории…",
            move |v| {
                v.recover_history_cleanup(&path)
                    .map(|count| format!("Восстановлено снимков · {count}"))
            },
            cx,
        );
    }
    fn history_job(
        &mut self,
        message: &str,
        operation: impl FnOnce(&Vault) -> vault::Result<String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.move_progress = Some(message.into());
        let v = self.v.clone();
        let job = cx.background_executor().spawn(async move { operation(&v) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                s.move_progress = None;
                s.status = result.unwrap_or_else(|e| e);
                s.load_history(true, cx);
                cx.notify()
            });
        })
        .detach()
    }
}
