use super::*;
mod dates;
mod destination;
mod enter;
mod layout;
pub(crate) use dates::HistoryDates;
pub(crate) use enter::{Enter, Origin};
pub(crate) mod link_cursor;
pub(crate) mod link_menu;
mod outgoing;
pub(crate) use outgoing::Guard;
#[derive(Default)]
pub(super) struct State {
    pub(crate) saved: vault::MainPanel,
    pub(crate) outline: Option<crate::outline::Live>,
    pub(crate) properties: crate::properties::Panel,
    pub(crate) catalog: crate::properties::CatalogPanel,
    pub(super) linked_status: words::LinkedStatus,
    pub(super) outgoing_count: words::OutgoingCount,
    pub(super) plain: bool,
    pub(super) companion_links: Option<(bool, backlinks::Panel)>,
    pub(super) outgoing: bool,
    links: outgoing::Panel,
    pub(super) pin: Option<EntityId>,
    pub(super) outgoing_pin: Option<EntityId>,
    pub(super) footnote_pin: Option<EntityId>,
    pub(super) outline_pin: Option<EntityId>,
    pub(super) property_pin: Option<EntityId>,
    pub(super) cache: Option<(String, Vec<vault::Outgoing>)>,
    pub(super) page: usize,
    pub(super) suggestions: Option<suggestions::Panel>,
    pub(super) details: Option<(usize, usize)>,
    destinations: std::cell::RefCell<destination::Cache>,
    pub(super) history_scroll: UniformListScrollHandle,
    pub(super) expiry_scroll: UniformListScrollHandle,
    pub(super) history_request: Option<Arc<()>>,
    pub(super) history_error: Option<String>,
    pub(super) history_stamp: Arc<()>,
    pub(crate) secondary_history: bool,
    date_scroll: UniformListScrollHandle,
    pub(crate) history_dates: HistoryDates,
    pub(crate) history_base: Option<usize>,
    pub(super) history_owner: Option<(EntityId, String, String)>,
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
        // A package shortcut must follow the same view rules as its built-in
        // counterpart, including search in a PDF, board or web reader.
        if let Cmd::Extension(id, command) = c
            && let Some(
                builtin @ (Cmd::FilesPane
                | Cmd::FindTabs
                | Cmd::RecentTabs
                | Cmd::FindInNote(false)
                | Cmd::Read
                | Cmd::GoBack
                | Cmd::GoForward
                | Cmd::Cycle(_)
                | Cmd::NewTab
                | Cmd::Reopen
                | Cmd::Unlinked),
            ) = self.package_builtin(id, command)
        {
            return self.supports_view_command(&builtin);
        }
        !self.special_view()
            || (self.can_move_tree() && matches!(c, Cmd::RenameEntry(_) | Cmd::MoveTreeFiles | Cmd::UndoMove))
            || (self.pdf.active.is_some() && matches!(c,Cmd::Pdf(_) | Cmd::FindInNote(false)))
            || (matches!(c, Cmd::CopyUri | Cmd::CopyObsidianUri | Cmd::CopyVaultPath | Cmd::CopyNoteLink)
                && self.reference_path().is_some())
            || (self.graph.is_some() && matches!(c, Cmd::Pin))
            || ((self.board.is_some() || self.active_web_find_page().is_some()) && matches!(c, Cmd::FindInNote(false)))
            || (self.selected_link(false).is_some() && editor_menu::linked_action(c))
            || (self.selected_link(false).is_some()
                && matches!(
                    c,
                    Cmd::Read
                        | Cmd::Pin
                        | Cmd::LinkedTab
                        | Cmd::LinkedPopout
                        | Cmd::LinkedBacklinks
                        | Cmd::ReloadHistory
                        | Cmd::HistoryArchive(_)
                        | Cmd::HistoryEdge(_)
                        | Cmd::Inspect(_)
                        | Cmd::HistoryPeriod
                        | Cmd::Link(..)
                        | Cmd::CursorLink(_)
                        | Cmd::CursorTag(_)
                        | Cmd::CycleCursor(_)
                        | Cmd::SearchTag(..)
                        | Cmd::Rename
                        | Cmd::MoveCurrent
                        | Cmd::CopyUri | Cmd::CopyObsidianUri
                        | Cmd::CopyPath
                        | Cmd::OpenExternal
                        | Cmd::GoToLine | Cmd::GoToHeading | Cmd::GoToBlock
                        | Cmd::FoldAll(_)
                        | Cmd::ToggleFold | Cmd::FoldCursor(_) | Cmd::FoldBranch(_)
                        | Cmd::FoldLevel(_)
                        | Cmd::FindInNote(false)
                        | Cmd::CopyVaultPath
                        | Cmd::CopyNoteLink
                        | Cmd::Reveal
                        | Cmd::Graph(true)
                        | Cmd::LocalGraphWindow
                        | Cmd::PinPanel(_)
                        | Cmd::AddPanelProperty(_)
                ))
            || matches!(c, Cmd::RefreshIndex | Cmd::SearchRebuild(_) | Cmd::ToggleRibbon | Cmd::FocusRibbon | Cmd::ImportClip | Cmd::SyncScroll | Cmd::FontLarger | Cmd::FontSmaller | Cmd::FontReset | Cmd::InterfaceZoom(_) | Cmd::ToggleSpellcheck | Cmd::ToggleDefaultView | Cmd::SwitchTheme | Cmd::ThemeMode(_))
            || (self.empty_index().is_some() && matches!(c, Cmd::Extension(..)))
            // A declarative panel can describe any main tab. Other package
            // actions must still pass their own document-specific checks.
            || (self.file_host.is_none() && self.graph_host.is_none()
                && (matches!(c, Cmd::PackageView(..))
                    || matches!(c, Cmd::Extension(_, command)
                        if matches!(&command.action, vault::extensions::Action::View { .. }))))
            || (self.rename.is_some()
                && matches!(
                    c,
                    Cmd::BrowseDestination | Cmd::EditMove | Cmd::RefreshMove | Cmd::PlanMove | Cmd::ApplyMove(_) | Cmd::Page(_)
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
                    Cmd::RotateGroups | Cmd::BalanceGroups | Cmd::ToggleGroupZoom | Cmd::NextGroup | Cmd::PreviousGroup | Cmd::FocusGroup(_)
                ))
            || (matches!(c, Cmd::Menu | Cmd::Pin)
                && (self.web.active.is_some() || self.active_file_path().is_some()))
            || matches!(c, Cmd::CloseSide(_) | Cmd::MarkCursor(_))
            || (matches!(c, Cmd::CloseOthers) && (self.web.active.is_some() || self.empty_index().is_some()))
            || (matches!(c, Cmd::Spread(_) | Cmd::Pin | Cmd::CloseOthers) && self.active_file_path().is_some())
            || matches!(c, Cmd::Split(_) | Cmd::Popout)
            || matches!(c, Cmd::Stack | Cmd::CenterStack | Cmd::PanStack(_))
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
                    Cmd::Link(..)
                        | Cmd::SplitLink(..) | Cmd::LinkBeside(..)
                        | Cmd::WindowLink(..)
                        | Cmd::LinkPage(_)
                        | Cmd::Suggest(_)
                        | Cmd::LinkDetails(..)
                        | Cmd::LinkSource(..)
                )
                && self.outgoing_tab().is_some())
            || (self.empty_index().is_some()
                && matches!(c, Cmd::PinLinks | Cmd::Mention(_))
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
        } else if self.history.is_some() && !self.sidebar.secondary_history {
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
            RightTab::Outgoing => self.sidebar.outgoing_pin,
            RightTab::Backlinks | RightTab::Mentions => self.sidebar.pin,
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
    pub(super) fn outgoing_tab(&self) -> Option<&Tab> {
        self.panel_note(RightTab::Outgoing)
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
            RightTab::Outgoing => self.sidebar.outgoing_pin = id,
            RightTab::Backlinks | RightTab::Mentions => self.sidebar.pin = id,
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
            || !self.inspector_shows(kind)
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
            &mut self.sidebar.outgoing_pin,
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
        let refreshed = self.sidebar.suggestions.as_ref().and_then(|p| {
            let (tab, _) = self.outgoing_source()?;
            self.refresh_saved_suggestions(p, tab, None, cx)
        });
        if self
            .sidebar
            .suggestions
            .as_ref()
            .is_some_and(|p| !p.current(self))
        {
            self.sidebar.saved.suggestion_position = self
                .sidebar
                .suggestions
                .take()
                .filter(|p| !p.draft)
                .map(|p| p.snapshot());
        }
        self.sync_outgoing(w, cx);
        if let Some(panel) = refreshed {
            self.sidebar.suggestions = Some(panel);
        }
        self.restore_main_suggestions(cx);
    }
    pub(crate) fn history_visible(&self) -> bool {
        self.history.is_some() && self.sidebar_visible() && self.inspector_shows(RightTab::History)
    }

    pub(crate) fn history_blocks_dialogs(&self) -> bool {
        self.sidebar.cleanup.is_some()
            || (self.history.is_some()
                && !self.sidebar.secondary_history
                && self.companion_kind().is_none())
    }

    pub(crate) fn history_matches(&self, path: &str) -> bool {
        self.history_visible()
            && self
                .sidebar
                .history_owner
                .as_ref()
                .is_some_and(|(id, saved, rev)| {
                    saved == path
                        && self.visible_note().is_some_and(|t| {
                            !t.opening
                                && t.e.entity_id() == *id
                                && t.n.path == path
                                && t.n.rev == *rev
                        })
                })
    }

    pub(crate) fn close_primary_history(&mut self) {
        if !self.sidebar.secondary_history && self.history.is_some() {
            self.clear_history();
        }
    }

    pub(crate) fn dismiss_history(&mut self) {
        if self.sidebar.saved.companion == Some(RightTab::History) {
            self.sidebar.saved.companion = None;
        }
        self.clear_history();
    }

    pub(super) fn sync_history_owner(&mut self, cx: &mut Context<Self>) {
        let secondary = self.companion_kind() == Some(RightTab::History);
        if self.sidebar.secondary_history && !secondary {
            self.clear_history();
        }
        if secondary && self.history.is_none() {
            self.load_history(true, cx);
            return;
        }
        if !self.history_visible() {
            if self.sidebar.cleanup.is_some() {
                self.sidebar.cleanup = None;
                self.sidebar.history_base = None;
                self.sidebar.history_stamp = Arc::new(());
            }
            return;
        }
        let changed = match (self.visible_note(), self.sidebar.history_owner.as_ref()) {
            (Some(t), Some((id, path, rev))) => {
                t.e.entity_id() != *id || t.n.path != *path || t.n.rev != *rev
            }
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.load_history(true, cx);
        }
    }

    pub(crate) fn history_entries(&self) -> Option<&[vault::Snapshot]> {
        self.sidebar
            .cleanup
            .as_ref()
            .map(|plan| plan.entries())
            .or(self.history.as_deref())
    }

    pub(crate) fn compare_history(
        &mut self,
        left: usize,
        right: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.history_visible()
            || left == right
            || self.sidebar.history_request.is_some()
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.jump_busy(cx)
        {
            return false;
        }
        let Some(items) = self.history_entries() else {
            return false;
        };
        let (Some(a), Some(b)) = (items.get(left), items.get(right)) else {
            return false;
        };
        let Some((_, path, _)) = &self.sidebar.history_owner else {
            return false;
        };
        if !self.history_matches(path) || a.path != *path || b.path != *path || a.same_entry(b) {
            return false;
        }
        self.inspect_snapshot(a.clone(), Some(b.clone()), false, w, cx);
        cx.notify();
        self.review.is_some()
    }

    fn comparison_button(
        &self,
        index: usize,
        header: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let lang = self.appearance.language;
        let stamp = Arc::downgrade(&self.sidebar.history_stamp);
        let base = self.sidebar.history_base;
        let selected = base == Some(index);
        let (label, tip) = match (base, selected) {
            (None, _) => (
                lang.text("А", "A"),
                lang.text(
                    "Выбрать первую версию для сравнения",
                    "Select the first version to compare",
                ),
            ),
            (_, true) => (
                lang.text("А ×", "A ×"),
                lang.text("Снять выбор первой версии", "Clear first version"),
            ),
            _ => (
                lang.text("Б", "B"),
                lang.text("Сравнить с выбранной версией А", "Compare with version A"),
            ),
        };
        let hover = self.selected();
        div()
            .id((
                if header {
                    "history-clear"
                } else {
                    "history-pair"
                },
                index,
            ))
            .flex_none()
            .w(px(42.))
            .h(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .when(selected, |d| {
                d.bg(self.panel_active()).text_color(self.accent())
            })
            .hover(move |d| d.bg(hover))
            .child(label)
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                if !stamp.ptr_eq(&Arc::downgrade(&s.sidebar.history_stamp))
                    || s.sidebar.history_base != base
                    || !s.history_entries().is_some_and(|items| index < items.len())
                {
                    return;
                }
                if let Some(first) = base.filter(|&first| first != index) {
                    s.compare_history(first, index, w, cx);
                } else {
                    s.sidebar.history_base = (!selected).then_some(index);
                    cx.notify();
                }
            }))
    }

    pub(crate) fn clear_history(&mut self) {
        self.history = None;
        self.sidebar.secondary_history = false;
        self.sidebar.history_stamp = Arc::new(());
        self.sidebar.history_base = None;
        self.sidebar.history_dates = Default::default();
        self.sidebar.date_scroll = Default::default();
        self.sidebar.history_owner = None;
        self.sidebar.history_request = None;
        self.sidebar.history_error = None;
        self.sidebar.interrupted = None;
        self.sidebar.cleanup = None;
        self.sidebar.history_scroll = Default::default();
    }

    pub(super) fn load_history(&mut self, full: bool, cx: &mut Context<Self>) {
        let full = full && self.workspace.recovery_enabled;
        let secondary = full && self.companion_kind() == Some(RightTab::History);
        self.clear_history();
        self.sidebar.secondary_history = secondary;
        self.history = full.then(Vec::new);
        let Some(t) = self.panel_note(RightTab::History) else {
            return;
        };
        let path = t.n.path.clone();
        let editor = t.e.entity_id();
        let revision = t.n.rev.clone();
        if full {
            self.sidebar.history_owner = Some((editor, path.clone(), revision.clone()));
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
        let job = cx.background_executor().spawn(async move {
            HistoryDates::load(&v, &target, query, || cancel.strong_count() == 0)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                if request.strong_count() == 0 {
                    return;
                }
                s.sidebar.history_request = None;
                if full != s.history.is_some()
                    || s.sidebar_without_note()
                    || !s.panel_note(RightTab::History).is_some_and(|t| {
                        t.e.entity_id() == editor
                            && t.n.path == path
                            && (!full || t.n.rev == revision)
                    })
                {
                    if full {
                        cx.notify();
                    }
                    return;
                }
                match result {
                    Ok((items, pending, dates)) => {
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
                            s.sidebar.history_dates = dates;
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
        let lang = self.appearance.language;
        use RightTab::*;
        let side = panel_order::Side::Right;
        let mut tabs = [
            (
                "properties",
                (
                    Properties,
                    Icon::Settings,
                    lang.text("Свойства", "Properties"),
                ),
            ),
            (
                "outline",
                (Outline, Icon::Outline, lang.text("Структура", "Outline")),
            ),
            (
                "backlinks",
                (
                    Backlinks,
                    Icon::Incoming,
                    lang.text("Обратные ссылки", "Backlinks"),
                ),
            ),
            (
                "outgoing",
                (
                    Outgoing,
                    Icon::Outgoing,
                    lang.text("Исходящие ссылки", "Outgoing links"),
                ),
            ),
            (
                "mentions",
                (
                    Mentions,
                    Icon::Mention,
                    lang.text("Без ссылки", "Unlinked mentions"),
                ),
            ),
            ("tags", (Tags, Icon::Tag, lang.text("Теги", "Tags"))),
            (
                "footnotes",
                (Footnotes, Icon::Footnote, lang.text("Сноски", "Footnotes")),
            ),
            (
                "history",
                (
                    History,
                    Icon::Clock,
                    lang.text("История версий", "Version history"),
                ),
            ),
        ];
        side.sort(self, &mut tabs);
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

    pub(super) fn split_inspector(&self) -> bool {
        self.left
            && self.sidebar_visible()
            && self.drafts.is_none()
            && self.trash.is_none()
            && !self.navigation_inspectors().is_empty()
    }

    pub(super) fn inspector_docked(&self) -> bool {
        self.split_inspector()
            && self.right_tabs().iter().any(|(key, (tab, _, _))| {
                *tab == self.right_tab() && self.navigation_inspectors().contains(*key)
            })
    }

    pub(super) fn inspector_strip(&self) -> bool {
        self.inspector_docked()
            && self.right_tabs().iter().any(|(key, (tab, _, _))| {
                !self.navigation_inspectors().contains(*key) && self.enabled(&command(*tab))
            })
    }

    pub(super) fn can_show_companion(&self, kind: RightTab) -> bool {
        let key = match kind {
            RightTab::Tags if self.workspace.tags => "tags",
            RightTab::Outline if self.workspace.outline => "outline",
            RightTab::Footnotes if self.workspace.footnotes => "footnotes",
            RightTab::Outgoing if self.workspace.outgoing => "outgoing",
            RightTab::Properties if self.workspace.properties => "properties",
            RightTab::Backlinks if self.workspace.backlinks => "backlinks",
            RightTab::Mentions if self.workspace.backlinks => "mentions",
            RightTab::History if self.workspace.recovery_enabled => "history",
            _ => return false,
        };
        self.split_inspector()
            && !self.inspector_docked()
            && self.navigation_inspectors().contains(key)
    }

    pub(super) fn companion_kind(&self) -> Option<RightTab> {
        if !self.split_inspector() {
            return None;
        }
        // History opens on explicit selection only. Closing it must not trigger
        // a new full history query on the next render.
        self.sidebar
            .saved
            .companion
            .filter(|&k| self.can_show_companion(k))
            .or_else(|| {
                use RightTab::*;
                [
                    Tags, Outline, Footnotes, Outgoing, Properties, Backlinks, Mentions,
                ]
                .into_iter()
                .find(|&k| self.can_show_companion(k))
            })
    }

    pub(crate) fn inspector_composing(&self, cx: &App) -> bool {
        let footnotes = self.footnote_list.borrow();
        self.tag_filter_composing(None, cx)
            || [
                self.outline_input(),
                footnotes.input.as_ref(),
                self.sidebar.properties.input.as_ref(),
                self.sidebar.catalog.input.as_ref(),
                self.sidebar.links.input.as_ref(),
                self.backlinks.as_ref().map(|p| &p.filter),
                self.sidebar
                    .companion_links
                    .as_ref()
                    .map(|(_, p)| &p.filter),
            ]
            .into_iter()
            .flatten()
            .any(|q| q.read(cx).is_composing())
    }

    pub(super) fn select_companion(
        &mut self,
        kind: RightTab,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use RightTab::*;
        self.sidebar.saved.companion = Some(kind);
        self.sync_history_owner(cx);
        self.sync_tag_views(cx);
        let input = match kind {
            Tags => {
                self.sync_tag_filter(None, w, cx);
                self.focus_tags(None, w, cx);
                None
            }
            Outline => {
                self.sync_outline(w, cx);
                self.outline_input().cloned()
            }
            Backlinks | Mentions => {
                self.sync_companion_links(w, cx);
                self.sidebar
                    .companion_links
                    .as_ref()
                    .and_then(|(_, p)| p.show_filter.then(|| p.filter.clone()))
            }
            Footnotes => {
                self.sync_footnotes(w, cx);
                self.footnote_list.borrow().input.clone()
            }
            Outgoing => {
                self.sync_outgoing(w, cx);
                self.sidebar.links.input.clone()
            }
            Properties => {
                self.sync_properties(w, cx);
                if self.sidebar.catalog.active {
                    self.sidebar.catalog.input.clone()
                } else {
                    self.sidebar.properties.input.clone()
                }
            }
            _ => None,
        };
        if let Some(q) = input {
            q.update(cx, |q, cx| q.focus(w, cx));
        }
        cx.notify();
    }

    pub(super) fn inspector_shows(&self, kind: RightTab) -> bool {
        self.right_tab() == kind || self.companion_kind() == Some(kind)
    }

    pub(super) fn inspector_header(&self, docked: bool, cx: &Context<Self>) -> Div {
        self.right_header(
            if docked {
                self.companion_kind().unwrap_or_else(|| self.right_tab())
            } else {
                self.right_tab()
            },
            None,
            !docked && self.inspector_docked(),
            docked,
            |key, tab| {
                self.enabled(&command(tab))
                    && (!self.split_inspector()
                        || self.navigation_inspectors().contains(key) == docked)
            },
            |s, tab, w, cx| {
                if s.right_tab() != tab
                    && !(tab == RightTab::History && s.history_visible())
                    && s.enabled(&command(tab))
                {
                    s.action(command(tab), w, cx)
                }
            },
            cx,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn right_header(
        &self,
        kind: RightTab,
        host: Option<WindowId>,
        vertical: bool,
        docked: bool,
        enabled: impl Fn(&str, RightTab) -> bool,
        select: impl Fn(&mut Desk, RightTab, &mut Window, &mut Context<Desk>) + Copy + 'static,
        cx: &Context<Self>,
    ) -> Div {
        let labels = self.sidebar_labels() && !vertical;
        let mut active = None;
        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .when(vertical, |bar| {
                bar.flex_col().w(px(40.)).h_full().bg(self.panel())
            })
            .when(!vertical, |bar| bar.w_full().h(px(40.)));
        let side = panel_order::Side::Right;
        let tabs = self.right_tabs();
        let visible: Vec<_> = tabs
            .iter()
            .filter(|(key, (tab, _, _))| enabled(key, *tab))
            .map(|(key, _)| *key)
            .collect();
        for (key, (tab, icon, label)) in tabs {
            if !visible.contains(&key) {
                continue;
            }
            if kind == tab {
                active = visible.iter().position(|k| *k == key);
            }
            let hover = self.chrome_hover();
            let item = div()
                .id(("sidebar-tab", tab as usize))
                .role(Role::Button)
                .aria_label(if kind == tab {
                    format!(
                        "{} · {}",
                        label,
                        self.appearance.language.text("выбрано", "selected")
                    )
                } else {
                    label.to_owned()
                })
                .when(vertical, |item| {
                    item.w(px(32.)).min_h(px(32.)).max_h(px(40.))
                })
                .flex_1()
                .min_w(px(32.))
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .rounded_sm()
                .when(kind == tab, |e| e.bg(self.panel_active()))
                .when(kind != tab, |e| e.hover(move |e| e.bg(hover)))
                .child(self.glyph(icon, 16.))
                .when(labels, |item| {
                    item.flex_none()
                        .px_2()
                        .gap_1()
                        .max_w(px(152.))
                        .child(panel_order::caption(label))
                })
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                .on_click(cx.listener(move |s, _, w, cx| {
                    select(s, tab, w, cx);
                }));
            header =
                header.child(self.panel_tab(item, side, key, label, &visible, host, vertical, cx));
        }
        let name = if docked { "docked" } else { "inspector" };
        self.panel_headers
            .render(self, header, host, name, &visible, active, vertical)
    }

    pub(super) fn sidebar_view(
        &self,
        width: Pixels,
        secondary: Option<RightTab>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        use RightTab::*;
        let kind = secondary.unwrap_or_else(|| self.right_tab());
        let frame = div()
            .id(if secondary.is_some() {
                "sidebar-secondary"
            } else {
                "sidebar"
            })
            .w(width)
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(self.panel());
        if !self.sidebar_visible() {
            return frame;
        }
        let header = self.inspector_header(secondary.is_some() || self.inspector_docked(), cx);
        let mut right = div()
            .id(("sidebar-body", kind as usize))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2();
        let mut frame = frame.child(header);
        if kind == Properties && !self.workspace.properties {
            return frame.child(
                right.child(lang.text("Выберите доступную панель", "Select an available pane")),
            );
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
                            .child(self.btn(
                                19731,
                                lang.text("Заметка", "Note").into(),
                                Cmd::Properties,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .rounded_md()
                            .when(all, |d| d.bg(self.selected()))
                            .child(self.btn(
                                19732,
                                lang.text("Все свойства", "All properties").into(),
                                Cmd::AllProperties,
                                cx,
                            )),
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
                Properties => lang.text("Свойства", "Properties"),
                Outline => lang.text("Структура", "Outline"),
                Backlinks => lang.text("Обратные ссылки", "Backlinks"),
                Outgoing => lang.text("Исходящие ссылки", "Outgoing links"),
                Mentions => lang.text("Упоминания без ссылки", "Unlinked mentions"),
                Footnotes => lang.text("Сноски", "Footnotes"),
                History => lang.text("История версий", "Version history"),
                Tags => unreachable!(),
            };
            return frame.child(
                right
                    .child(div().py_2().text_xs().child(label.to_uppercase()))
                    .child(lang.text("Откройте заметку", "Open a note")),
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
                            if secondary.is_some() { 19889 } else { 19 },
                            if pinned {
                                lang.text("Открепить", "Unpin")
                            } else {
                                lang.text("Закрепить", "Pin")
                            }
                            .into(),
                            if matches!(kind, Outline | Footnotes | Properties | Outgoing) {
                                Cmd::PinPanel(kind)
                            } else {
                                Cmd::PinLinks
                            },
                            cx,
                        ),
                    ),
            );
        }
        if kind == Tags {
            if let Some(tags) = &self.tags {
                return frame.child(self.tag_view(tags, None, &self.term, cx).p_2());
            }
        } else if let Some(t) = document {
            if kind == Outline {
                let Some(input) = self.outline_input() else {
                    return frame.child(
                        right.child(lang.text("Обновление структуры…", "Updating outline…")),
                    );
                };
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
            } else if kind == Footnotes {
                let (header, rows, scroll) = self.footnote_view(t, cx);
                frame = frame.child(header);
                right = right.track_scroll(&scroll).child(rows);
            } else if matches!(kind, Backlinks | Mentions) {
                if secondary.is_some() {
                    if let Some((_, p)) = &self.sidebar.companion_links {
                        right = right.track_scroll(&p.scroll).child(self.mentions_view(
                            Some(p.filter.entity_id()),
                            p,
                            cx,
                        ));
                    }
                } else if let Some(p) = &self.backlinks {
                    right = right
                        .track_scroll(&p.scroll)
                        .child(self.mentions_view(None, p, cx));
                }
            } else if kind == History
                && let Some(items) = &self.history
            {
                if self.sidebar.history_request.is_some() {
                    return frame
                        .child(right.child(lang.text("Загрузка истории…", "Loading history…")));
                }
                if let Some(plan) = &self.sidebar.cleanup
                    && plan.path() == t.n.path
                {
                    let count = plan.entries().len();
                    let mut controls = div().flex().flex_wrap().child(self.btn(
                        19995,
                        lang.text("Отмена", "Cancel").into(),
                        Cmd::CancelExpiry,
                        cx,
                    ));
                    let text = if count == 0 {
                        lang.text(
                            "Нет старых версий для удаления",
                            "No older versions to delete",
                        )
                        .to_owned()
                    } else if !self.history_cleanup_ready(cx) || plan.revision() != t.n.rev {
                        lang.text("Очистка недоступна. Завершите ввод и сохранение, проверьте конфликты.",
                            "Cleanup unavailable. Finish input and saving, and check for conflicts.").to_owned()
                    } else {
                        controls = controls.child(div().rounded_md().bg(rgba(0xe0526238)).child(
                            self.btn(
                                19996,
                                format!("{} · {count}", lang.text("Удалить", "Delete")),
                                Cmd::ApplyExpiry(plan.clone()),
                                cx,
                            ),
                        ));
                        let period = plan.retention().label_in(lang);
                        let bytes = plan.bytes();
                        match lang {
                            vault::UiLanguage::Ru => format!(
                                "Безвозвратно удалить версии старше {period}? Всего {bytes} Б. Последняя версия и черновики останутся."
                            ),
                            vault::UiLanguage::En => format!(
                                "Permanently delete versions older than {period} ({bytes} bytes)? The latest version and drafts will be kept."
                            ),
                        }
                    };
                    if let Some(base) = self.sidebar.history_base.filter(|i| *i < count) {
                        controls = controls
                            .child(self.comparison_button(base, true, cx))
                            .child(format!(
                                "{} · {} · {}",
                                lang.text("А", "A"),
                                plan.entries()[base].local_time(),
                                lang.text("выберите Б", "choose B")
                            ));
                    }
                    let entries = plan.clone();
                    return frame
                        .child(div().px_2().truncate().child(format!(
                            "{} · {}",
                            lang.text("Очистка", "Cleanup"),
                            t.n.path
                        )))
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
                                            Some(
                                                div()
                                                    .h(px(38.))
                                                    .w_full()
                                                    .overflow_hidden()
                                                    .flex()
                                                    .items_center()
                                                    .when(count > 1, |row| {
                                                        row.child(s.comparison_button(i, false, cx))
                                                    })
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .flex_1()
                                                            .overflow_hidden()
                                                            .child(s.btn(
                                                                20000 + i,
                                                                format!(
                                                                    "{} · {} {}",
                                                                    item.local_time(),
                                                                    item.bytes,
                                                                    lang.text("Б", "B")
                                                                ),
                                                                Cmd::Inspect(item.clone()),
                                                                cx,
                                                            )),
                                                    ),
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                }),
                            )
                            .track_scroll(&self.sidebar.expiry_scroll)
                            .flex_1()
                            .min_h_0()
                            .w_full(),
                        );
                }
                let mut toolbar = div().flex().flex_wrap().items_center().child(self.btn(
                    19990,
                    lang.text("Обновить", "Refresh").into(),
                    Cmd::ReloadHistory,
                    cx,
                ));
                toolbar = toolbar.child(self.btn(
                    19988,
                    lang.text("Архив…", "Archive…").into(),
                    Cmd::HistoryArchive(t.n.path.clone()),
                    cx,
                ));
                if secondary.is_some() {
                    toolbar = toolbar.child(self.btn(
                        19989,
                        lang.text("Закрыть", "Close").into(),
                        Cmd::History,
                        cx,
                    ));
                }
                if let Some(error) = &self.sidebar.history_error {
                    return frame.child(toolbar).child(right.child(error.clone()));
                }
                let interrupted = self.sidebar.interrupted.as_ref() == Some(&t.n.path);
                if interrupted && self.selected_link(false).is_none() {
                    frame=frame.child(div().p_2().text_sm().child(lang.text("Очистка не завершена. Можно вернуть снимки в историю, не меняя заметку.", "Cleanup was interrupted. You can restore snapshots to history without changing the note."))
                        .child(self.btn(19997,lang.text("Вернуть снимки", "Restore snapshots").into(),Cmd::RecoverExpiry(t.n.path.clone()),cx)));
                }
                if self.sidebar.history_dates.open {
                    return frame.child(self.history_dates_view(cx));
                }
                if self.sidebar.history_dates.rows.len() > 1 {
                    toolbar = toolbar.child(self.date_button(
                        None,
                        lang.text("По дате…", "By date…").into(),
                        cx,
                    ));
                }
                if items.len() > 1 {
                    toolbar = toolbar
                        .child(self.btn(
                            19991,
                            lang.text("↑ Новые", "↑ Newest").into(),
                            Cmd::HistoryEdge(false),
                            cx,
                        ))
                        .child(self.btn(
                            19992,
                            lang.text("↓ Старые", "↓ Oldest").into(),
                            Cmd::HistoryEdge(true),
                            cx,
                        ));
                }
                frame = frame
                    .child(div().px_3().py_1().truncate().child(format!(
                        "{} · {} · {}",
                        lang.text("Версий", "Versions"),
                        items.len(),
                        t.n.path
                    )))
                    .child(toolbar)
                    .when(items.len() > 1, |d| {
                        let hint = self
                            .sidebar
                            .history_base
                            .and_then(|i| items.get(i))
                            .map_or_else(
                                || {
                                    lang.text(
                                        "Сравнить версии · выберите А, затем Б",
                                        "Compare versions · Select A, then B",
                                    )
                                    .to_owned()
                                },
                                |a| {
                                    format!(
                                        "{} · {}  →  {}",
                                        lang.text("А", "A"),
                                        a.local_time(),
                                        lang.text("выберите Б", "choose B")
                                    )
                                },
                            );
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .px_3()
                                .py_1()
                                .text_xs()
                                .child(div().flex_1().min_w_0().truncate().child(hint))
                                .when_some(self.sidebar.history_base, |d, i| {
                                    d.child(self.comparison_button(i, true, cx))
                                }),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .child(self.btn(
                                19993,
                                format!(
                                    "{} · {}",
                                    lang.text("Срок", "Retention"),
                                    self.workspace.retention.label_in(lang)
                                ),
                                Cmd::HistoryPeriod,
                                cx,
                            ))
                            .when(
                                self.history_cleanup_ready(cx)
                                    && !interrupted
                                    && self.workspace.retention != vault::Retention::Unlimited
                                    && !items.is_empty(),
                                |d| {
                                    d.child(self.btn(
                                        19994,
                                        lang.text("Очистить…", "Clean up…").into(),
                                        Cmd::PreviewExpiry,
                                        cx,
                                    ))
                                },
                            ),
                    );
                if items.is_empty() {
                    return frame.child(right.child(lang.text("Нет снимков", "No snapshots")));
                }
                return frame.child(
                    uniform_list(
                        "note-history",
                        items.len(),
                        cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                            let Some(items) = &s.history else {
                                return Vec::new();
                            };
                            range
                                .filter_map(|i| {
                                    let item = items.get(i)?;
                                    let kind = item.version_label(lang);
                                    let label = format!(
                                        "{} · {kind} · {} {}",
                                        item.local_time(),
                                        item.bytes,
                                        lang.text("Б", "B")
                                    );
                                    Some(
                                        div()
                                            .h(px(38.))
                                            .w_full()
                                            .overflow_hidden()
                                            .flex()
                                            .items_center()
                                            .when(items.len() > 1, |d| {
                                                d.child(s.comparison_button(i, false, cx))
                                            })
                                            .child(
                                                div().min_w_0().flex_1().overflow_hidden().child(
                                                    s.btn(
                                                        20000 + i,
                                                        label,
                                                        Cmd::Inspect(item.clone()),
                                                        cx,
                                                    ),
                                                ),
                                            ),
                                    )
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
            right = right.child(lang.text("Откройте заметку", "Open a note"));
        }
        frame.child(right)
    }
}

impl Desk {
    pub(crate) fn history_cleanup_ready(&self, cx: &App) -> bool {
        self.selected_link(false).is_none()
            && self.visible_note().is_some_and(|t| {
                self.history_matches(&t.n.path)
                    && t.conflict.is_none()
                    && !t.e.read(cx).is_composing()
                    && !self
                        .pending_save
                        .as_ref()
                        .is_some_and(|p| p.contains(t.e.entity_id()))
            })
    }

    pub(super) fn preview_expiry(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.panel_index(RightTab::History) else {
            return;
        };
        let path = self.tabs[i].n.path.clone();
        if !self.history_cleanup_ready(cx)
            || self.sidebar.history_request.is_some()
            || self.sidebar.cleanup.is_some()
        {
            return;
        }
        let owner_path = path.clone();
        let policy = self.workspace.retention;
        self.sidebar.history_error = None;
        self.sidebar.history_stamp = Arc::new(());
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
                if s.history_matches(&owner_path)
                    && s.selected_link(false).is_none()
                    && s.workspace.retention == policy
                {
                    match result {
                        Ok(plan)
                            if s.visible_note().is_some_and(|t| {
                                t.conflict.is_none() && plan.revision() == t.n.rev
                            }) =>
                        {
                            s.sidebar.history_stamp = Arc::new(());
                            s.sidebar.history_base = None;
                            s.sidebar.expiry_scroll = Default::default();
                            s.sidebar.cleanup = Some(Arc::new(plan));
                        }
                        Ok(_) => {
                            s.sidebar.history_error = Some(
                                s.appearance
                                    .language
                                    .text(
                                        "Версия заметки изменилась. Обновите историю.",
                                        "Note revision changed. Refresh history.",
                                    )
                                    .into(),
                            )
                        }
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
        if !self.history_matches(plan.path())
            || self.selected_link(false).is_some()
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
        // Joining a save can advance the revision after the initial UI check.
        if self.tabs[i].n.rev != plan.revision() || !self.history_matches(plan.path()) {
            self.status = self
                .appearance
                .language
                .text(
                    "Версия заметки изменилась. Проверьте очистку заново.",
                    "Note revision changed. Preview cleanup again.",
                )
                .into();
            self.load_history(true, cx);
            return;
        }
        self.sidebar.cleanup = None;
        self.sidebar.history_base = None;
        let lang = self.appearance.language;
        self.history_job(
            lang.text("Очистка истории версий…", "Cleaning up version history…"),
            plan.path().to_owned(),
            move |v| {
                v.apply_history_cleanup(&plan).map(|count| {
                    format!(
                        "{} · {count}",
                        lang.text("Удалено старых версий", "Old versions deleted")
                    )
                })
            },
            cx,
        );
    }
    pub(super) fn recover_expiry(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.history_matches(&path)
            || self.selected_link(false).is_some()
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
        let lang = self.appearance.language;
        self.history_job(
            lang.text("Восстановление истории…", "Restoring history…"),
            path.clone(),
            move |v| {
                v.recover_history_cleanup(&path).map(|count| {
                    format!(
                        "{} · {count}",
                        lang.text("Восстановлено снимков", "Snapshots restored")
                    )
                })
            },
            cx,
        );
    }
    pub(crate) fn history_job(
        &mut self,
        message: &str,
        path: String,
        operation: impl FnOnce(&Vault) -> vault::Result<String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let receipt = self.recovery_receipt.take();
        if self
            .sidebar
            .history_owner
            .as_ref()
            .is_some_and(|(_, p, _)| p == &path)
        {
            self.sidebar.history_stamp = Arc::new(());
        }
        let panel = Arc::downgrade(&self.sidebar.history_stamp);
        self.move_progress = Some(message.into());
        let v = self.v.clone();
        let job = cx.background_executor().spawn(async move { operation(&v) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                s.move_progress = None;
                s.invalidate_window_history(Some(&path));
                let same_panel = panel.ptr_eq(&Arc::downgrade(&s.sidebar.history_stamp))
                    && s.sidebar
                        .history_owner
                        .as_ref()
                        .is_some_and(|(_, p, _)| p == &path);
                let refresh = s.history_matches(&path);
                if let Some(receipt) = receipt {
                    let _ = receipt
                        .result
                        .set(result.as_ref().map(|_| path).map_err(Clone::clone));
                }
                s.status = result.unwrap_or_else(|e| e);
                if refresh {
                    s.load_history(true, cx);
                } else if same_panel {
                    // A hidden primary panel must reload on its next appearance.
                    s.sidebar.history_owner = None;
                }
                cx.notify()
            });
        })
        .detach()
    }
}

impl Desk {
    pub(super) fn translate_link_filters(
        &self,
        lang: vault::UiLanguage,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.translate_window_filters(lang, w, cx);
        for catalog in std::iter::once(&self.sidebar.catalog)
            .chain(self.window_mentions.values().map(|r| &r.catalog))
        {
            if let Some(input) = &catalog.input {
                input.update(cx, |q, cx| {
                    q.set_placeholder(
                        lang.text("Найти свойство в хранилище", "Find property in vault"),
                        w,
                        cx,
                    )
                });
            }
        }
        for tab in self.tabs.iter().chain(self.linked_sources.values()) {
            if let Some(input) = &tab.outline.input {
                input.update(cx, |q, cx| {
                    q.set_placeholder(lang.text("Найти заголовок", "Find heading"), w, cx)
                });
            }
        }
        let footnotes = self.footnote_list.borrow().input.clone();
        if let Some(input) = footnotes {
            input.update(cx, |q, cx| {
                q.set_placeholder(lang.text("Найти сноску", "Find footnote"), w, cx)
            });
        }
        if let Some(input) = &self.sidebar.properties.input {
            input.update(cx, |q, cx| {
                q.set_placeholder(
                    lang.text("Найти свойство или значение", "Find property or value"),
                    w,
                    cx,
                )
            });
        }
        if let Some(input) = &self.sidebar.links.input {
            input.update(cx, |q, cx| {
                q.set_placeholder(
                    lang.text("Найти ссылку или подпись", "Find a link or label"),
                    w,
                    cx,
                );
            });
        }
        let panels = self
            .backlinks
            .iter()
            .chain(self.sidebar.companion_links.iter().map(|(_, p)| p))
            .chain(self.linked_backlinks.iter().map(|l| &l.panel))
            .chain(self.tabs.iter().filter_map(|t| t.footer.as_ref()))
            .chain(
                self.window_mentions
                    .values()
                    .flat_map(|r| [&r.panel, &r.plain]),
            );
        for panel in panels {
            panel.filter.update(cx, |q, cx| {
                q.set_placeholder(lang.text("Фильтр по запросу", "Filter by query"), w, cx);
            });
        }
    }
}
