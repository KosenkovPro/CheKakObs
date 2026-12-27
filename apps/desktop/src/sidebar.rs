use super::*;
mod enter;
mod layout;
pub(crate) use enter::{Enter, Origin};
mod outgoing;
pub(crate) use outgoing::Guard;
#[derive(Default)]
pub(super) struct State {
    pub(crate) saved: vault::MainPanel,
    pub(crate) outline: Option<crate::outline::Live>,
    pub(crate) properties: crate::properties::Panel,
    pub(crate) catalog: crate::properties::CatalogPanel,
    pub(super) linked_status: words::LinkedStatus,
    pub(super) plain: bool,
    pub(super) outgoing: bool,
    links: outgoing::Panel,
    pub(super) pin: Option<EntityId>,
    pub(super) footnote_pin: Option<EntityId>,
    pub(super) outline_pin: Option<EntityId>,
    pub(super) property_pin: Option<EntityId>,
    pub(super) cache: Option<(String, Vec<vault::Outgoing>)>,
    pub(super) page: usize,
    pub(super) suggestions: Option<suggestions::Panel>,
    pub(super) details: Option<(usize, usize, String)>,
    pub(super) history_scroll: UniformListScrollHandle,
    pub(super) history_request: Option<Arc<()>>,
    pub(super) history_error: Option<String>,
    pub(super) history_stamp: Arc<()>,
    pub(super) history_owner: Option<(EntityId, String)>,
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
        self.visible_note().is_none()
    }

    pub(super) fn supports_view_command(&self, c: &Cmd) -> bool {
        !self.special_view()
            || (self.board.is_some() && matches!(c, Cmd::FindInNote(false)))
            || (self.selected_link(false).is_some()
                && matches!(
                    c,
                    Cmd::Read
                        | Cmd::Pin
                        | Cmd::LinkedTab
                        | Cmd::LinkedPopout
                        | Cmd::LinkedBacklinks
                        | Cmd::ReloadHistory
                        | Cmd::HistoryEdge(_)
                        | Cmd::Inspect(_)
                        | Cmd::HistoryPeriod
                        | Cmd::Link(..)
                        | Cmd::CursorLink(_)
                        | Cmd::CursorTag(_)
                        | Cmd::SearchTag(..)
                        | Cmd::Rename
                        | Cmd::MoveCurrent
                        | Cmd::CopyUri
                        | Cmd::CopyPath
                        | Cmd::OpenExternal
                        | Cmd::GoToLine
                        | Cmd::FoldAll(_)
                        | Cmd::ToggleFold
                        | Cmd::FoldLevel(_)
                        | Cmd::FindInNote(false)
                        | Cmd::CopyVaultPath
                        | Cmd::CopyNoteLink
                        | Cmd::Reveal
                        | Cmd::Graph(true)
                        | Cmd::PinPanel(_)
                        | Cmd::AddPanelProperty(_)
                ))
            || matches!(c, Cmd::ImportClip | Cmd::SyncScroll)
            || (self.empty_index().is_some() && matches!(c, Cmd::Extension(..)))
            || (self.rename.is_some()
                && matches!(
                    c,
                    Cmd::BrowseDestination | Cmd::EditMove | Cmd::PlanMove | Cmd::ApplyMove(_)
                ))
            || matches!(
                c,
                Cmd::WindowLinked(..)
                    | Cmd::DockLinked(..)
                    | Cmd::SelectLinked(_)
                    | Cmd::CloseLinked(_)
                    | Cmd::DocumentMention(_, _)
            )
            || Self::board_command(c)
            || (self.split.is_some()
                && matches!(
                    c,
                    Cmd::RotateGroups | Cmd::BalanceGroups | Cmd::NextGroup | Cmd::PreviousGroup | Cmd::FocusGroup(_)
                ))
            || (matches!(c, Cmd::Menu)
                && (self.web.active.is_some() || self.active_file_path().is_some()))
            || (matches!(c, Cmd::Spread(_)) && self.active_file_path().is_some())
            || matches!(c, Cmd::Split(_) | Cmd::Popout)
            || (matches!(c, Cmd::Stack) && self.web.active.is_none())
            || (self.split.is_some()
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
                    Cmd::PinPanel(kind) => self.pinned_id(*kind).is_some(),
                    Cmd::AddPanelProperty(_) => self.pinned_id(RightTab::Properties).is_some(),
                    _ => false,
                })
            || (self.empty_index().is_some()
                && matches!(
                    c,
                    Cmd::PinLinks
                        | Cmd::Link(..)
                        | Cmd::LinkBeside(..)
                        | Cmd::WindowLink(..)
                        | Cmd::LinkPage(_)
                        | Cmd::Suggest(_)
                        | Cmd::LinkDetails(..)
                        | Cmd::LinkSource(..)
                        | Cmd::Mention(_)
                )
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
                        | Cmd::CycleRight(_)
                        | Cmd::Tags
                        | Cmd::Outline
                        | Cmd::Properties
                        | Cmd::AllProperties
                        | Cmd::Backlinks
                        | Cmd::Unlinked
                        | Cmd::Outgoing
                        | Cmd::Footnotes
                        | Cmd::History
                ))
    }

    pub(super) fn right_tab(&self) -> RightTab {
        use RightTab::*;
        if self.main_tags().is_some() {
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
    pub(super) fn visible_note(&self) -> Option<&Tab> {
        if let Some(link) = self.selected_link(false) {
            return self.link_source(link.source);
        }
        if self.special_view() || self.graph.is_some() {
            return None;
        }
        self.tabs.get(self.active)
    }

    fn pinned_id(&self, kind: RightTab) -> Option<EntityId> {
        let id = match kind {
            RightTab::Footnotes => self.sidebar.footnote_pin,
            RightTab::Outline => self.sidebar.outline_pin,
            RightTab::Properties => self.sidebar.property_pin,
            RightTab::Backlinks | RightTab::Outgoing | RightTab::Mentions => self.sidebar.pin,
            _ => None,
        }?;
        self.link_source(id).map(|_| id)
    }

    pub(super) fn panel_note(&self, kind: RightTab) -> Option<&Tab> {
        if let Some(id) = self.pinned_id(kind) {
            self.link_source(id)
        } else {
            self.visible_note()
        }
    }
    pub(super) fn panel_note_mut(&mut self, kind: RightTab) -> Option<&mut Tab> {
        let id = self.panel_note(kind)?.e.entity_id();
        self.linked_sources
            .get_mut(&id)
            .or_else(|| self.tabs.iter_mut().find(|t| t.e.entity_id() == id))
    }
    pub(super) fn panel_index(&self, kind: RightTab) -> Option<usize> {
        let id = self.panel_note(kind)?.e.entity_id();
        self.tabs.iter().position(|t| t.e.entity_id() == id)
    }
    pub(super) fn panel_path(&self, kind: RightTab) -> Option<String> {
        Some(self.link_source(self.pinned_id(kind)?)?.n.path.clone())
    }
    pub(super) fn pinned_path(&self) -> Option<String> {
        self.panel_path(RightTab::Backlinks)
    }
    pub(super) fn link_tab(&self) -> Option<&Tab> {
        self.panel_note(RightTab::Backlinks)
    }
    pub(super) fn toggle_panel_pin(&mut self, kind: RightTab) {
        let id = if self.pinned_id(kind).is_some() {
            None
        } else {
            self.panel_note(kind).map(|t| t.e.entity_id())
        };
        match kind {
            RightTab::Footnotes => self.sidebar.footnote_pin = id,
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
        let Some(t) = self.panel_note(kind) else {
            return false;
        };
        if t.e.entity_id() != id
            || t.opening
            || t.conflict.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return false;
        }
        if self.special_view()
            || !self
                .tabs
                .get(self.active)
                .is_some_and(|t| t.e.entity_id() == id)
            || self
                .split
                .as_ref()
                .is_some_and(|p| !p.state.current.contains(&t.n.path))
        {
            let path = t.n.path.clone();
            if !self.sync(w, cx) {
                return false;
            }
            if self.linked_sources.contains_key(&id) {
                self.open(path, w, cx);
            } else {
                self.visit_panel_note(path, w, cx);
            }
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
    pub(super) fn update_outgoing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        for slot in [
            &mut self.sidebar.pin,
            &mut self.sidebar.footnote_pin,
            &mut self.sidebar.outline_pin,
            &mut self.sidebar.property_pin,
        ] {
            if slot.is_some_and(|id| {
                !self.linked_sources.contains_key(&id)
                    && !self.tabs.iter().any(|t| t.e.entity_id() == id)
            }) {
                *slot = None;
            }
        }
        if self
            .sidebar
            .suggestions
            .as_ref()
            .is_some_and(|p| !p.current(self))
        {
            self.sidebar.suggestions = None;
        }
        self.sync_outgoing(w, cx);
    }
    pub(super) fn sync_history_owner(&mut self, cx: &mut Context<Self>) {
        if self.history.is_none() || !self.sidebar_visible() {
            return;
        }
        let changed = match (self.visible_note(), self.sidebar.history_owner.as_ref()) {
            (Some(t), Some((id, path))) => t.e.entity_id() != *id || t.n.path != *path,
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.load_history(true, cx);
        }
    }

    pub(super) fn load_history(&mut self, full: bool, cx: &mut Context<Self>) {
        self.sidebar.history_stamp = Arc::new(());
        self.sidebar.history_owner = None;
        self.sidebar.history_request = None;
        self.sidebar.history_error = None;
        self.sidebar.interrupted = None;
        self.sidebar.cleanup = None;
        self.sidebar.history_scroll = Default::default();
        let full = full && self.workspace.recovery_enabled;
        self.history = full.then(Vec::new);
        let Some(t) = self.panel_note(RightTab::History) else {
            return;
        };
        let path = t.n.path.clone();
        let editor = t.e.entity_id();
        if full {
            self.sidebar.history_owner = Some((editor, path.clone()));
        }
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
                        .panel_note(RightTab::History)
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
    pub(super) fn right_tabs(&self) -> [(&'static str, (RightTab, Icon, &'static str)); 8] {
        use RightTab::*;
        let side = panel_order::Side::Right;
        let mut tabs = [
            ("properties", (Properties, Icon::Settings, "Свойства")),
            ("outline", (Outline, Icon::Outline, "Структура")),
            ("backlinks", (Backlinks, Icon::Incoming, "Обратные ссылки")),
            ("outgoing", (Outgoing, Icon::Outgoing, "Исходящие ссылки")),
            ("mentions", (Mentions, Icon::Mention, "Без ссылки")),
            ("tags", (Tags, Icon::Tag, "Теги")),
            ("footnotes", (Footnotes, Icon::Footnote, "Сноски")),
            ("history", (History, Icon::Clock, "История версий")),
        ];
        side.sort(&self.workspace, &mut tabs);
        tabs
    }

    pub(crate) fn adjacent_right_tab(
        &self,
        current: RightTab,
        forward: bool,
        enabled: impl Fn(RightTab) -> bool,
    ) -> Option<RightTab> {
        let tabs = self
            .right_tabs()
            .into_iter()
            .map(|(_, (tab, _, _))| tab)
            .filter(|tab| enabled(*tab))
            .collect::<Vec<_>>();
        panel_order::adjacent(&tabs, current, forward)
    }

    pub(crate) fn right_header(
        &self,
        kind: RightTab,
        enabled: impl Fn(RightTab) -> bool,
        select: impl Fn(&mut Desk, RightTab, &mut Window, &mut Context<Desk>) + Copy + 'static,
        cx: &Context<Self>,
    ) -> Div {
        let mut header = div().flex().w_full().h(px(40.)).flex_none().items_center();
        let side = panel_order::Side::Right;
        let tabs = self.right_tabs();
        let visible: Vec<_> = tabs
            .iter()
            .filter(|(_, (tab, _, _))| enabled(*tab))
            .map(|(key, _)| *key)
            .collect();
        for (key, (tab, icon, label)) in tabs {
            if !visible.contains(&key) {
                continue;
            }
            let hover = self.chrome_hover();
            let item = div()
                .id(("sidebar-tab", tab as usize))
                .role(Role::Button)
                .aria_label(label)
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .rounded_sm()
                .when(kind == tab, |e| e.bg(self.panel_active()))
                .when(kind != tab, |e| e.hover(move |e| e.bg(hover)))
                .child(self.glyph(icon, 16.))
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                .on_click(cx.listener(move |s, _, w, cx| {
                    select(s, tab, w, cx);
                }));
            header = header.child(self.panel_tab(item, side, key, label, &visible, cx));
        }
        header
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
        let header = self.right_header(
            kind,
            |tab| self.enabled(&command(tab)),
            |s, tab, w, cx| {
                if s.right_tab() != tab && s.enabled(&command(tab)) {
                    s.action(command(tab), w, cx)
                }
            },
            cx,
        );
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
        if kind == Properties {
            let all = self.sidebar.catalog.active;
            frame = frame.child(
                div()
                    .flex()
                    .px_2()
                    .gap_1()
                    .child(
                        div()
                            .rounded_md()
                            .when(!all, |d| d.bg(self.selected()))
                            .child(self.btn(19731, "Заметка".into(), Cmd::Properties, cx)),
                    )
                    .child(
                        div()
                            .rounded_md()
                            .when(all, |d| d.bg(self.selected()))
                            .child(self.btn(19732, "Все свойства".into(), Cmd::AllProperties, cx)),
                    ),
            );
            if all {
                let (controls, rows, scroll) = self.catalog_view(cx);
                return frame
                    .child(controls)
                    .child(right.track_scroll(&scroll).child(rows));
            }
        }
        let document = self.panel_note(kind);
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
        if matches!(
            kind,
            Backlinks | Outgoing | Mentions | Outline | Footnotes | Properties
        ) && let Some(t) = document
        {
            let pinned = self.pinned_id(kind).is_some();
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
                            if matches!(kind, Outline | Footnotes | Properties) {
                                Cmd::PinPanel(kind)
                            } else {
                                Cmd::PinLinks
                            },
                            cx,
                        ),
                    ),
            );
        }
        if let Some(tags) = self.main_tags() {
            right = right.child(self.tag_view(tags, None, &self.term, cx));
        } else if let Some(t) = document {
            if let Some(input) = &self.outline_panel {
                let motion = t.outline.motion.clone();
                let outline_rows = self.outline_view(t, cx);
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
                    .child(outline_rows);
            } else if self.footnote_panel {
                let (header, rows, scroll) = self.footnote_view(t, cx);
                frame = frame.child(header);
                right = right.track_scroll(&scroll).child(rows);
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
                if interrupted && self.selected_link(false).is_none() {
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
                                self.selected_link(false).is_none()
                                    && !interrupted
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
                let (header, list, scroll) = self.outgoing_view(cx);
                frame = frame.child(header);
                right = right.track_scroll(&scroll).child(list);
            } else {
                let (header, list, scroll) = self.properties_view(t, cx);
                frame = frame.child(header);
                right = right.track_scroll(&scroll).child(list);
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
        if self.wait_for_recovery(cx) {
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
        if self.wait_for_recovery(cx) {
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
