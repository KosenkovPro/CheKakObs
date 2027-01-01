use super::*;
use crate::popout::linked::Linked;
type Page = Arc<vault::LiveNotes>;
type Positions = Vec<(usize, usize)>;

impl Desk {
    pub(crate) fn visible_mirrors(&self) -> impl Iterator<Item = &Rc<Linked>> {
        self.mirror_hosts().map(|(_, link)| link)
    }

    pub(super) fn mirror_hosts(
        &self,
    ) -> impl Iterator<Item = (live_media::PlayerHost, &Rc<Linked>)> {
        use live_media::PlayerHost;
        let panes = [PaneTarget::Active, PaneTarget::Secondary]
            .into_iter()
            .chain(
                self.grid
                    .branches
                    .iter()
                    .map(|(_, p)| PaneTarget::Branch(p.mirror.entity_id())),
            )
            .filter_map(|target| Some((PlayerHost::Pane(target), self.pane_link(target)?)));
        panes.chain(self.popouts.iter().filter_map(|&window| {
            let id = &window.window_id();
            let row = self.window_rows.get(id)?;
            if self.window_slides.contains_key(id) {
                return None;
            }
            let slot = self
                .window_blanks
                .get(id)?
                .iter()
                .position(|selected| *selected)?;
            Some((PlayerHost::Window(window), row.links.get(&slot)?))
        }))
    }

    // A mirror can outlive the writer's visible pane. Poll its Markdown model
    // once, including while the writer is parked or displaying reading mode.
    pub(super) fn card_sources(&self) -> impl Iterator<Item = Surface<'_>> {
        let mut seen = std::collections::HashSet::new();
        self.media_views()
            .filter(|(h, v)| !v.reading && (h.is_some() || self.graph.is_none()))
            .map(|(_, view)| view)
            .chain(
                self.visible_mirrors()
                    .filter_map(|l| self.link_source(l.source).map(Tab::surface)),
            )
            .filter(move |v| seen.insert(v.e.entity_id()))
    }
}

#[derive(Default)]
struct State {
    generation: u64,
    local: live_media::Sources,
    visible: Positions,
    text: Option<Rope>,
    owner: Option<WeakEntity<Desk>>,
}

impl State {
    fn positions(&self, editor: &EditorState) -> Positions {
        let Some(notes) = &self.local.notes else {
            return vec![];
        };
        let active: Vec<_> = editor
            .selections()
            .into_iter()
            .map(|(r, _)| lines(editor.text(), r))
            .collect();
        notes
            .cards
            .iter()
            .enumerate()
            .filter(|&(_, card)| {
                !active
                    .iter()
                    .any(|a| a.start < card.range.end && card.range.start < a.end)
            })
            .map(|(i, card)| (i, self.local.card_page(card)))
            .collect()
    }
}

pub(crate) struct MirrorCards {
    pub(crate) editor: Entity<EditorState>,
    pub(super) media: Rc<live_media::Media>,
    state: Rc<RefCell<State>>,
    _watch: Subscription,
}

impl MirrorCards {
    pub(crate) fn new(
        editor: Entity<EditorState>,
        media: Rc<live_media::Media>,
        cx: &mut App,
    ) -> Rc<Self> {
        let state = Rc::new(RefCell::new(State::default()));
        let weak = Rc::downgrade(&state);
        let visuals = Rc::downgrade(&media);
        let watch = cx.observe(&editor, move |editor, cx| {
            if let Some(media) = visuals.upgrade() {
                media.pdf_state.borrow().observe(&editor, cx);
            }
            let Some(state) = weak.upgrade() else { return };
            let state = state.borrow();
            let field = editor.read(cx);
            if let Some(text) = &state.text
                && (!ropes_are_instances(text, field.text())
                    || state.visible != state.positions(field))
                && let Some(owner) = state.owner.as_ref().and_then(|d| d.upgrade())
            {
                cx.notify(owner.entity_id());
            }
        });
        Rc::new(Self {
            editor,
            media,
            state,
            _watch: watch,
        })
    }

    pub(crate) fn assets(&self, mut add: impl FnMut(&vault::LiveAsset)) {
        let state = self.state.borrow();
        let Some(page) = &state.local.notes else {
            return;
        };
        for &(i, sheet) in &state.visible {
            for (_, asset) in page.cards[i]
                .page_rows(sheet)
                .iter()
                .flat_map(|r| &r.assets)
            {
                add(asset);
            }
        }
    }

    pub(super) fn sync(&self, d: &Desk, link: &Linked, cx: &mut Context<Desk>) {
        let mut state = self.state.borrow_mut();
        let field = self.editor.read(cx);
        let tab = d.link_source(link.source);
        let source = tab.and_then(|t| {
            t.live.0.borrow().as_ref().and_then(|s| {
                if !d.note_live(t)
                    || !s.projected
                    || t.opening
                    || field.is_composing()
                    || !ropes_are_instances(t.e.read(cx).text(), &s.source)
                    || (state.generation != s.media.notes_generation
                        || !state
                            .text
                            .as_ref()
                            .is_some_and(|r| ropes_are_instances(r, field.text())))
                        && field.text() != &s.source
                {
                    return None;
                }
                Some((s.media.notes_generation, s.media.notes.clone()?))
            })
        });
        let mut cards = vec![];
        if let Some((generation, page)) = source {
            let previous_generation = state.generation;
            if state.generation != generation {
                // Rebase this pane's fold choices without adopting another
                // pane's later clicks. Unmodified rows remain shared via Arc.
                let page = if let Some(old) = &state.local.notes {
                    let mut fresh = (*page).clone();
                    fresh.restore_folds(old);
                    Arc::new(fresh)
                } else {
                    page
                };
                state.local.set_notes(page);
                state.generation = generation;
            }
            state.owner = Some(cx.weak_entity());
            state.text = Some(field.text().clone());
            let next = state.positions(field);
            // Image and formula queues run before the media pass. Revisit
            // them only when their input changes, never after every paint.
            if state.visible != next || previous_generation != generation {
                cx.notify();
            }
            state.visible = next;
            if let Some(page) = &state.local.notes {
                cards.extend(
                    state
                        .visible
                        .iter()
                        .map(|&(i, sheet)| (page.clone(), i, sheet)),
                );
            }
        } else {
            *state = State::default();
        }
        drop(state);
        if self.media.cards.replace(
            cards,
            &d.v,
            d.appearance.light,
            d.workspace.show_indent_guides(),
            &d.figures,
            &d.pictures,
        ) {
            self.media.cancel_picture_press();
            self.editor
                .update(cx, |field, cx| field.refresh_spacers(cx));
        }
    }

    pub(crate) fn snapshot(
        &self,
        tab: &Tab,
        cx: &App,
    ) -> Result<Option<(Page, Positions, u64)>, &'static str> {
        let Some((_, _, generation)) = tab.visible_note_cards(cx)? else {
            return Ok(None);
        };
        let state = self.state.borrow();
        let field = self.editor.read(cx);
        if state.generation != generation
            || field.is_composing()
            || !state
                .text
                .as_ref()
                .is_some_and(|r| ropes_are_instances(r, field.text()))
            || state.visible != state.positions(field)
        {
            return Err("Wait for linked cards to synchronize");
        }
        Ok(Some((
            state.local.notes.clone().ok_or("Wait for linked cards")?,
            state.visible.clone(),
            state.local.notes_generation,
        )))
    }

    pub(crate) fn change(
        &self,
        tab: &Tab,
        page: &Page,
        action: &live_cards::Action,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        let stale = "Card changed. Refresh desktop_note_cards";
        let (current, visible, _) = self.snapshot(tab, cx)?.ok_or(stale)?;
        if !Arc::ptr_eq(&current, page) {
            return Err(stale);
        }
        match *action {
            live_cards::Action::Page { card, from, to } => {
                let item = page.cards.get(card).ok_or(stale)?;
                if !visible.contains(&(card, from)) || to >= item.page_count() {
                    return Err(stale);
                }
                self.state
                    .borrow_mut()
                    .local
                    .card_pages
                    .insert(item.range.start, to);
                video::reveal_embed(item.range.start, &self.editor, cx);
            }
            live_cards::Action::Fold {
                card,
                row,
                collapsed,
                nested,
            } => {
                let item = page.cards.get(card).ok_or(stale)?;
                let sheet = item.row_page(row).ok_or(stale)?;
                if !visible.contains(&(card, sheet)) {
                    return Err(stale);
                }
                let next = page.fold_block(card, row, collapsed, nested).ok_or(stale)?;
                let mut state = self.state.borrow_mut();
                state.local.set_notes(Arc::new(next));
                state.visible = state.positions(self.editor.read(cx));
            }
            _ => return Err("Expected page or fold"),
        }
        cx.notify();
        Ok(())
    }
}

use crate::popout::linked::MarkerAction;
use crate::preview::NoteAction;
use crate::reading::source::Location;
use serde_json::Value;

enum WindowAction {
    Marker(MarkerAction),
    Card(NoteAction),
    Media(crate::mcp_session::embeds::Target),
}

pub(crate) struct WindowRequest {
    pub handle: AnyWindowHandle,
    slot: usize,
    link: Rc<Linked>,
    action: WindowAction,
}

impl WindowRequest {
    pub(crate) fn current(&self, d: &Desk, w: &Window, cx: &App) -> bool {
        w.window_handle() == self.handle
            && popout::selected_link_editor(d, w, cx, self.slot)
            && d.linked_tab(self.handle, self.slot)
                .is_some_and(|l| Rc::ptr_eq(&l, &self.link))
    }

    pub(crate) fn apply(
        self,
        mut reply: Value,
        pop: &mut popout::Popout,
        w: &mut Window,
        cx: &mut Context<popout::Popout>,
    ) -> chekakobs_mcp::Reply {
        let task = matches!(
            &self.action,
            WindowAction::Marker(MarkerAction::Toggle(_))
                | WindowAction::Card(NoteAction::CardTask(..))
        );
        let accepted = match self.action {
            WindowAction::Marker(MarkerAction::Toggle(task)) => pop.window_mirror_task(task, w, cx),
            WindowAction::Marker(MarkerAction::Navigate(visit)) => {
                pop.window_mirror_marker(visit, w, cx)
            }
            WindowAction::Card(action) => pop.mirror_card_jump(&self.link, action, w, cx),
            WindowAction::Media(player) => pop.play_mirror_embed(player, w, cx),
        };
        if !accepted {
            return Err("Linked action refused. Refresh desktop_views and the source note");
        }
        if task {
            reply["applied"] = Value::Bool(true);
            reply["transferred"] = Value::Bool(true);
        }
        Ok(reply)
    }
}

impl MirrorCards {
    pub(crate) fn press(&self, ev: &MouseDownEvent) -> bool {
        self.media.press_picture(ev) || self.media.cards.press(ev)
    }
    pub(crate) fn release_visual(&self, ev: &MouseUpEvent) -> Option<NoteAction> {
        self.media.pictures.at(ev.position)?;
        let (path, cmd) = self.media.release_image(ev)?;
        Some(
            cmd.map(NoteAction::Command)
                .unwrap_or(NoteAction::MirrorImage(path, None)),
        )
    }

    pub(crate) fn release(&self, ev: &MouseUpEvent) -> Option<(Page, live_cards::Action)> {
        let action = self.media.cards.release(ev);
        if let Some((path, _)) = self.media.release_image(ev) {
            let page = self.state.borrow().local.notes.clone()?;
            return Some((page, live_cards::Action::Picture(path)));
        }
        action
    }
}

impl Desk {
    pub(crate) fn mirror_card_command(
        &self,
        link: &Linked,
        command: &CardCommand,
        cx: &mut Context<Self>,
    ) -> Result<Option<NoteAction>, &'static str> {
        let (page, action) = link
            .cards()
            .and_then(|cards| {
                cards
                    .menu_view(self, link, cx)?
                    .card_command(self, command, cx)
            })
            .ok_or("Карточка изменилась. Откройте меню заново")?;
        self.mirror_card_click(link, page, action, cx)
    }

    pub(crate) fn mirror_card_click(
        &self,
        link: &Linked,
        page: Page,
        action: live_cards::Action,
        cx: &mut Context<Self>,
    ) -> Result<Option<NoteAction>, &'static str> {
        if !self.live_for(link.source) || self.jump_busy(cx) || self.mcp_dialog_open() {
            return Err("Карточка недоступна");
        }
        let tab = self.link_source(link.source).ok_or("Источник закрыт")?;
        self.linked_input(link, cx)
            .map_err(|_| "Дождитесь обновления заметки")?;
        let cards = link.cards().ok_or("Карточки недоступны")?;
        match action {
            live_cards::Action::Page { .. } | live_cards::Action::Fold { .. } => {
                cards.change(tab, &page, &action, cx)?;
                Ok(None)
            }
            live_cards::Action::Picture(path) => Ok(Some(NoteAction::CardPicture(page, path))),
            live_cards::Action::Task(task) => Ok(Some(NoteAction::CardTask(page, task))),
            live_cards::Action::Marker(target, toggle) => {
                Ok(Some(NoteAction::CardMarker(page, target, toggle)))
            }
            live_cards::Action::Link(from, target, m) => Ok(Some(NoteAction::CardLink(
                page,
                Cmd::clicked_link(from, target, m, false),
            ))),
        }
    }

    pub(crate) fn mirror_card_target(
        &mut self,
        link: &Linked,
        action: NoteAction,
        location: Location,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<Cmd>, &'static str> {
        let stale = "Card source changed. Refresh desktop_note_cards";
        if !self.live_for(link.source)
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
        {
            return Err(stale);
        }
        let (root, _) = self.linked_input(link, cx).map_err(|_| stale)?;
        let tab = self.link_source(link.source).ok_or(stale)?;
        if self.v.changed(&tab.n.path, &tab.n.rev) {
            return Err(stale);
        }
        let (current, _, _) = link.cards().ok_or(stale)?.snapshot(tab, cx)?.ok_or(stale)?;
        let valid = |page: &Page, from: &str| {
            Arc::ptr_eq(&current, page) && self.current_link_origin(&root, from, &page.sources, cx)
        };
        match action {
            NoteAction::CardLink(page, cmd) => {
                let (Cmd::Link(from, _)
                | Cmd::SplitLink(from, _, _)
                | Cmd::LinkBeside(from, _)
                | Cmd::WindowLink(from, _)) = &cmd
                else {
                    return Err(stale);
                };
                if !valid(&page, from) {
                    return Err(stale);
                }
                Ok(Some(cmd))
            }
            NoteAction::CardMarker(page, marker, toggle) => {
                if !valid(&page, &marker.origin.path) {
                    return Err(stale);
                }
                match marker.kind {
                    live_cards::Destination::Tag(tag) if self.workspace.search_enabled => {
                        Ok(Some(Cmd::SearchTag(tag, toggle)))
                    }
                    live_cards::Destination::Source(row, action) => {
                        let mut origin = marker.origin;
                        if origin.revision.is_empty() && origin.path == root {
                            let revision = self
                                .v
                                .buffer_revision(&tab.n, &tab.e.read(cx).value())
                                .map_err(|_| stale)?;
                            origin = Arc::new(vault::ReadingOrigin {
                                path: root,
                                revision,
                                base_path: None,
                            });
                        }
                        self.card_source_action(
                            location,
                            &origin,
                            row,
                            marker.table.as_ref(),
                            marker.code.as_deref(),
                            action,
                            w,
                            cx,
                        )
                        .map_err(|_| stale)?;
                        cx.notify();
                        Ok(None)
                    }
                    _ => Err("Enable tag search"),
                }
            }
            _ => Err(stale),
        }
    }

    pub(crate) fn mirror_picture_owner(
        &self,
        link: &Linked,
        page: &Page,
        path: &str,
        cx: &App,
    ) -> Option<EntityId> {
        if !self.live_for(link.source)
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
            || (self.v.local_media(path) != Some(vault::LocalMedia::Picture)
                && !(self.workspace.canvas && self.workspace.page_preview && self.v.is_board(path)))
        {
            return None;
        }
        let (root, editor) = self.linked_input(link, cx).ok()?;
        let tab = self.link_source(link.source)?;
        if self.v.changed(&root, &tab.n.rev) {
            return None;
        }
        let (current, visible, _) = link.cards()?.snapshot(tab, cx).ok()??;
        if !Arc::ptr_eq(page, &current) {
            return None;
        }
        visible
            .iter()
            .any(|&(i, sheet)| {
                page.cards[i].page_rows(sheet).iter().any(|row| {
                    row.assets
                        .iter()
                        .any(|(_, a)| matches!(a,vault::LiveAsset::Picture(p) if p.path == path))
                        && row.source.as_ref().is_none_or(|(origin, _)| {
                            self.current_link_origin(&root, &origin.path, &page.sources, cx)
                        })
                })
            })
            .then_some(editor.entity_id())
    }

    pub(crate) fn main_card_jump(
        &mut self,
        target: PaneTarget,
        link: &Rc<Linked>,
        jump: NoteAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if let NoteAction::CardTask(page, task) = jump {
            if !self.pane_link(target).is_some_and(|l| Rc::ptr_eq(l, link)) {
                return Err("Linked view changed");
            }
            let intent = link
                .card_task_intent(self, &page, task, cx)
                .ok_or("Refresh embedded tasks")?;
            if !self.main_mirror_task(target, intent, w, cx) {
                return Err("Task not applied. Refresh desktop_views and desktop_note_cards");
            }
            return Ok(());
        }
        if !target.focus(self, w, cx)
            || !self
                .selected_link(false)
                .is_some_and(|l| Rc::ptr_eq(link, l))
        {
            return Err("Linked view changed");
        }
        if let NoteAction::CardPicture(page, path) = jump {
            self.mirror_picture_owner(link, &page, &path, cx)
                .ok_or("Picture changed. Refresh desktop_note_cards")?;
            if self.v.is_board(&path) {
                self.preview_visit(vault::PreviewTarget::File(path, None), None, w, cx)?;
                return Ok(());
            }
            self.dismiss_hover(cx);
            self.show_picture(Some(path), w, cx);
            return Ok(());
        }
        if let Some(cmd) =
            self.mirror_card_target(link, jump, Location::Pane(PaneTarget::Active), w, cx)?
        {
            self.action(cmd, w, cx);
        }
        Ok(())
    }

    pub(crate) fn mirror_cards_request(
        &mut self,
        hit: Option<&tab_search::Hit>,
        pending: &mut Option<WindowRequest>,
        name: &str,
        args: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<Value>, &'static str> {
        let selected = hit.and_then(|h| h.selected_link(self));
        let target = hit.and_then(|h| h.visible_split_link(self));
        let stale = "Focus a linked note in Live Preview first";
        let window = selected.and_then(|(window, _, _)| window);
        let link = if let Some((Some(h), i, id)) = selected {
            if !h
                .update(cx, |_, other, cx| {
                    popout::selected_link_editor(self, other, cx, i)
                })
                .unwrap_or(false)
            {
                return Err(stale);
            }
            self.window_rows
                .get(&h.window_id())
                .and_then(|row| row.links.get(&i))
                .filter(|l| l.source == id)
        } else if let Some(target) = target {
            self.pane_link(target)
        } else if selected.is_some() || hit.is_none() && self.graph.is_none() {
            self.selected_link(false)
        } else {
            return Ok(None);
        };
        let Some(link) = link.cloned() else {
            if hit.is_some() {
                return Err(stale);
            }
            return Ok(None);
        };
        let links = matches!(
            name,
            "desktop_note_links" | "desktop_preview_link" | "desktop_follow_link"
        );
        let source_marker = matches!(name, "desktop_note_markers" | "desktop_marker_control")
            && matches!(args["kind"].as_str(), Some("list" | "rule"));
        if !self.live_for(link.source) && !links && !source_marker {
            return Err(stale);
        }
        let (_, editor) = self.linked_input(&link, cx).map_err(|_| stale)?;
        let tab = self.link_source(link.source).ok_or(stale)?;
        let embeds = matches!(name, "desktop_media_embeds" | "desktop_open_embed");
        if links || embeds || matches!(name, "desktop_note_markers" | "desktop_marker_control") {
            let (mut reply, action) = if embeds {
                use crate::mcp_session::embeds::ResultPage;
                if link.inline_preview(cx) != Some(true) {
                    return Err(stale);
                }
                let cards = link.cards().ok_or(stale)?;
                match self.media_catalog(
                    tab,
                    tab.surface(),
                    Some(&cards),
                    None,
                    None,
                    name,
                    args,
                    cx,
                )? {
                    ResultPage::List(page) => return Ok(Some(page)),
                    ResultPage::Canvas {
                        path,
                        marker: Some(at),
                        ..
                    } => {
                        let action = match args["operation"].as_str() {
                            Some("reveal") => live_media::CanvasAction::Reveal,
                            Some("preview") => live_media::CanvasAction::Preview,
                            _ => live_media::CanvasAction::Open,
                        };
                        (
                            serde_json::json!({"dispatched":true,"kind":"canvas"}),
                            Some(NoteAction::MirrorCanvas(path, Some(at), action)),
                        )
                    }
                    ResultPage::Canvas { .. } => return Err(stale),
                    ResultPage::Pdf(pdf) => {
                        let slot = pdf.slot.as_ref().ok_or(stale)?;
                        if cx.has_active_drag() || self.zoom.is_some() {
                            return Err("Finish the current interaction first");
                        }
                        pdf.reveal_live(cx);
                        if let Some(action) = pdf.action {
                            crate::pdf::InlineHost::Editor(Rc::downgrade(slot)).activate(
                                self,
                                &pdf.target,
                                action,
                                w,
                                cx,
                            );
                        }
                        cx.notify();
                        return Ok(Some(serde_json::json!({"dispatched":true,"kind":"pdf"})));
                    }
                    ResultPage::Picture { path, marker, .. } => (
                        serde_json::json!({"dispatched":true,"kind":"image"}),
                        Some(NoteAction::MirrorImage(path, marker)),
                    ),
                    ResultPage::PreviewMedia(player) => {
                        let attachment = player.live.as_ref().ok_or(stale)?;
                        let pos = if let Some(handle) = window {
                            if !attachment.valid_window(self, handle, cx) {
                                return Err(stale);
                            }
                            handle
                                .update(cx, |_, other, cx| self.agent_preview_position(other, cx))
                                .map_err(|_| stale)??
                        } else {
                            if !attachment.valid(self, target.unwrap_or(PaneTarget::Active), cx) {
                                return Err(stale);
                            }
                            self.agent_preview_position(w, cx)?
                        };
                        return self
                            .preview_visit_at(
                                vault::PreviewTarget::Media(player.path, player.time),
                                window,
                                pos,
                                cx,
                            )
                            .map(Some);
                    }
                    ResultPage::Open(player) => {
                        let stale = "Media changed. Refresh desktop_media_embeds";
                        if self.zoom.is_some() || cx.has_active_drag() {
                            return Err("Finish the current interaction first");
                        }
                        let attachment = player.live.as_ref().ok_or(stale)?;
                        if let Some(handle) = window {
                            if !attachment.valid_window(self, handle, cx) {
                                return Err(stale);
                            }
                            *pending = Some(WindowRequest {
                                handle,
                                slot: selected.ok_or(stale)?.1,
                                link,
                                action: WindowAction::Media(player),
                            });
                            return Ok(Some(serde_json::json!({"dispatched":true,"kind":"media"})));
                        }
                        let pane = target.unwrap_or(PaneTarget::Active);
                        if !attachment.valid(self, pane, cx) {
                            return Err(stale);
                        }
                        attachment.reveal(&editor, cx);
                        let anchor = web::Anchor::editor(pane, player.row, attachment.clone());
                        return self
                            .dispatch_media(anchor, player.path, player.time, w, cx)
                            .map(Some);
                    }
                }
            } else if links {
                self.note_link_request(
                    tab,
                    tab.surface(),
                    None,
                    window,
                    Some(editor),
                    name,
                    args,
                    w,
                    cx,
                )?
                .apply(self, cx)
            } else {
                if args["kind"] == "source" {
                    return Err("Use reading view for source markers");
                }
                if link.inline_preview(cx) != Some(self.live_for(link.source))
                    || !matches!(
                        args["kind"].as_str(),
                        Some("task" | "footnote" | "tag" | "rule" | "list")
                    )
                {
                    return Err(stale);
                }
                self.note_markers(
                    tab,
                    tab.surface(),
                    None,
                    None,
                    Some(&editor),
                    name,
                    args,
                    cx,
                )?
            };
            let Some(action) = action else {
                return Ok(Some(reply));
            };
            let dispatch = match action {
                NoteAction::EditorTask(mark) => {
                    MarkerAction::Toggle(link.task_intent(self, mark, cx).ok_or(stale)?)
                }
                other => MarkerAction::Navigate(link.marker_visit(self, other, cx).ok_or(stale)?),
            };
            if let Some(handle) = window {
                *pending = Some(WindowRequest {
                    handle,
                    slot: selected.ok_or(stale)?.1,
                    link,
                    action: WindowAction::Marker(dispatch),
                });
                return Ok(Some(reply));
            }
            let pane = target.unwrap_or(PaneTarget::Active);
            let task = matches!(&dispatch, MarkerAction::Toggle(_));
            let applied = match dispatch {
                MarkerAction::Toggle(task) => self.main_mirror_task(pane, task, w, cx),
                MarkerAction::Navigate(visit) => self.main_mirror_marker(pane, visit, w, cx),
            };
            if !applied && embeds {
                return Err("Picture changed. Refresh desktop_media_embeds");
            }
            if !applied && links {
                return Err("Link changed. Refresh desktop_views and desktop_note_links");
            }
            if !applied {
                return Err("Marker changed. Refresh desktop_views and desktop_note_markers");
            }
            if task {
                reply["applied"] = Value::Bool(true);
                reply["transferred"] = Value::Bool(true);
            }
            return Ok(Some(reply));
        }
        let cards = link.cards().ok_or(stale)?;
        let (mut reply, action) = self.note_cards(
            tab,
            tab.surface(),
            Some(&cards),
            window,
            None,
            name,
            args,
            cx,
        )?;
        if let Some(NoteAction::CardPreview(target, anchor)) = action {
            let position = if let Some(handle) = window {
                handle
                    .update(cx, |_, other, cx| self.agent_preview_position(other, cx))
                    .map_err(|_| stale)??
            } else {
                self.agent_preview_position(w, cx)?
            };
            self.mirror_agent_preview(target, anchor, cards.editor.clone(), window, position, cx);
        } else if let Some(action) = action {
            if let Some(handle) = window {
                *pending = Some(WindowRequest {
                    handle,
                    slot: selected.ok_or(stale)?.1,
                    link,
                    action: WindowAction::Card(action),
                });
            } else {
                let task = matches!(&action, NoteAction::CardTask(..));
                self.main_card_jump(target.unwrap_or(PaneTarget::Active), &link, action, w, cx)?;
                if task {
                    reply["applied"] = Value::Bool(true);
                    reply["transferred"] = Value::Bool(true);
                }
            }
        }
        Ok(Some(reply))
    }
}

impl Desk {
    pub(crate) fn hover_mirror_card(
        &mut self,
        link: &Linked,
        window: Option<AnyWindowHandle>,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.page_preview {
            return;
        }
        if self.live_for(link.source)
            && let Some(cards) = link.cards()
            && let Some((target, anchor)) = cards.media.cards.link_at(ev.position)
        {
            if self.mirror_card_anchor(cards.editor.entity_id(), window, &anchor, cx) {
                self.editor_preview((target, Some(anchor)), ev, cards.editor.clone(), window, cx);
            }
            return;
        }
        if crate::hotkeys::primary(ev.modifiers)
            && let Some(target) = link
                .cards()
                .and_then(|c| c.media.pictures.link_at(ev.position))
                .map(|(_, dest)| dest)
                .or_else(|| link.hover_destination(ev, cx))
            && let Ok((from, editor)) = self.linked_input(link, cx)
        {
            self.editor_preview(
                (vault::PreviewTarget::Link(from, target), None),
                ev,
                editor,
                window,
                cx,
            );
        }
    }

    pub(crate) fn mirror_card_anchor(
        &self,
        id: EntityId,
        window: Option<AnyWindowHandle>,
        anchor: &preview::CardAnchor,
        cx: &App,
    ) -> bool {
        self.live_for(id)
            && self
                .visible_link_editor(id, window)
                .is_some_and(|link| self.valid_link_card(link, id, anchor, cx))
    }

    pub(crate) fn visible_link_editor(
        &self,
        id: EntityId,
        window: Option<AnyWindowHandle>,
    ) -> Option<&Rc<Linked>> {
        let link = if let Some(h) = window {
            self.window_blanks
                .get(&h.window_id())
                .and_then(|b| b.iter().position(|v| *v))
                .and_then(|i| self.window_rows.get(&h.window_id())?.links.get(&i))
                .filter(|_| !self.window_slides.contains_key(&h.window_id()))
        } else {
            [PaneTarget::Active, PaneTarget::Secondary]
                .into_iter()
                .chain(
                    self.grid
                        .branches
                        .iter()
                        .map(|(_, p)| PaneTarget::Branch(p.mirror.entity_id())),
                )
                .filter_map(|target| self.pane_link(target))
                .find(|l| l.editor().is_some_and(|e| e.entity_id() == id))
        };
        link.filter(|l| l.editor().is_some_and(|e| e.entity_id() == id))
    }

    fn valid_link_card(
        &self,
        link: &Linked,
        id: EntityId,
        anchor: &preview::CardAnchor,
        cx: &App,
    ) -> bool {
        let Some(cards) = link.cards().filter(|c| c.editor.entity_id() == id) else {
            return false;
        };
        let Some(tab) = self.link_source(link.source) else {
            return false;
        };
        let state = cards.state.borrow();
        let field = cards.editor.read(cx);
        !tab.opening
            && tab.conflict.is_none()
            && !field.is_composing()
            && state
                .text
                .as_ref()
                .is_some_and(|text| ropes_are_instances(field.text(), text))
            && state
                .local
                .notes
                .as_ref()
                .is_some_and(|page| anchor.0.ptr_eq(&Arc::downgrade(page)))
            && state.visible.contains(&(anchor.1, anchor.2))
            && state.positions(field) == state.visible
            && tab.live.0.borrow().as_ref().is_some_and(|s| {
                s.media.notes_generation == state.generation
                    && !s.media.rebuild
                    && ropes_are_instances(tab.e.read(cx).text(), &s.source)
            })
    }
}
