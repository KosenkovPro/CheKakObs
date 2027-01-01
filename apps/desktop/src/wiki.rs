use super::*;
use gpui_component::input::Rope;
use ropey::{LineType, extra::esoterica::ropes_are_instances};
use std::sync::Weak;
use vault::suggest::{Cache, Choice, Query, Suggestions};

mod mcp;
mod page;
pub(crate) use page::Motion;
const PAGE: usize = 6;

pub(crate) fn tag_detail(
    lang: vault::UiLanguage,
    notes: usize,
    drafts: usize,
    canvases: usize,
    canvas_drafts: usize,
) -> String {
    let mut detail = format!(
        "{} · {notes}",
        lang.text("Заметок с тегом", "Notes with tag")
    );
    if drafts != 0 {
        detail.push_str(&format!(
            " · {} {drafts}",
            lang.text("из них черновиков", "including drafts")
        ));
    }
    if canvases != 0 {
        detail.push_str(&format!(
            " · {} {canvases}",
            lang.text("Холстов", "Canvases")
        ));
    }
    if canvas_drafts != 0 {
        detail.push_str(&format!(
            " · {} {canvas_drafts}",
            lang.text("из них черновиков", "including drafts")
        ));
    }
    detail
}

fn next_serial() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
pub(crate) struct CanvasInput {
    pub path: String,
    pub revision: String,
    pub target: Option<vault::CanvasMatch>,
    pub text: Rope,
}

#[derive(Default)]
pub(crate) struct LinkSnapshots {
    notes: Vec<(String, String, Option<Rope>)>,
    canvases: Vec<CanvasInput>,
}

impl LinkSnapshots {
    pub(crate) fn apply(self, cache: Cache, query: &Query, flag: &Weak<()>) -> Cache {
        if query.searches_fragments() || query.is_tag() {
            let cache = cache.with_canvas_tag_drafts(
                self.canvases
                    .into_iter()
                    .take_while(|_| flag.strong_count() != 0)
                    .map(|field| vault::suggest::CanvasTagDraft {
                        path: field.path,
                        revision: field.revision,
                        target: field.target,
                        text: field.text.to_string(),
                    }),
            );
            return cache.with_document_drafts(self.notes.into_iter().map(
                |(path, revision, text)| {
                    (path, revision, move || {
                        text.as_ref().map(ToString::to_string)
                    })
                },
            ));
        }
        cache.with_alias_drafts(
            self.notes
                .into_iter()
                .take_while(|_| flag.strong_count() != 0)
                .map(|(path, revision, text)| {
                    let header = text
                        .map(|rope| vault::quick::alias_prefix(rope.chars()))
                        .unwrap_or_default();
                    (path, revision, header)
                }),
        )
    }
}

#[derive(Default)]
pub(super) struct Wiki {
    pub dirty: Option<EntityId>,
    pub(super) cache: Cache,
    accepted_tag: Option<(EntityId, Rope)>,
    main_window: Option<AnyWindowHandle>,
    pub pairs: std::collections::HashMap<EntityId, Vec<(Weak<()>, vault::block_links::Pair)>>,
    pub popup: Option<Popup>,
    pub windows: std::collections::HashMap<WindowId, WindowCompletion>,
}

#[derive(Default)]
pub(super) struct WindowCompletion {
    dirty: Option<EntityId>,
    pub popup: Option<Popup>,
}

impl Wiki {
    pub(super) fn edited(&mut self, h: Option<AnyWindowHandle>, id: EntityId, text: &Rope) {
        if self
            .accepted_tag
            .as_ref()
            .is_some_and(|(editor, _)| *editor == id)
            && let Some((_, snapshot)) = self.accepted_tag.take()
            && ropes_are_instances(&snapshot, text)
        {
            return;
        }
        self.changed(h, id);
    }
    pub(super) fn changed(&mut self, h: Option<AnyWindowHandle>, id: EntityId) {
        if let Some(h) = h {
            self.windows.entry(h.window_id()).or_default().dirty = Some(id);
        } else {
            self.dirty = Some(id);
        }
    }

    fn take_dirty(&mut self, owner: Option<WindowId>) -> Option<EntityId> {
        match owner {
            Some(id) => self.windows.get_mut(&id)?.dirty.take(),
            None => self.dirty.take(),
        }
    }

    fn popup_in(&self, owner: Option<WindowId>) -> Option<&Popup> {
        match owner {
            Some(id) => self.windows.get(&id)?.popup.as_ref(),
            None => self.popup.as_ref(),
        }
    }

    fn slot(&mut self, owner: Option<WindowId>) -> &mut Option<Popup> {
        match owner {
            Some(id) => &mut self.windows.entry(id).or_default().popup,
            None => &mut self.popup,
        }
    }
}

pub(super) struct Popup {
    editor: EntityId,
    path: String,
    source: Rope,
    vault: Weak<Vault>,
    generation: Arc<()>,
    stamp: Arc<()>,
    serial: u64,
    task: Option<Task<()>>,
    at: usize,
    query: Query,
    anchor: Point<Pixels>,
    pub list: Suggestions,
    pub selected: usize,
    wheel: f32,
    navigated: bool,
    pub pending: bool,
}
impl Popup {
    fn current(&self, s: &Desk, w: &Window, cx: &App) -> bool {
        if !self.vault.ptr_eq(&Arc::downgrade(&s.v))
            || (!s.has_window(w.window_handle())
                && (s.preview() || s.graph.is_some() || s.special_view()))
            || s.picker.is_some()
            || s.rename.is_some()
            || s.manager.is_some()
            || s.slides.is_some()
            || s.pairing.is_some()
            || s.clip.is_some()
            || s.proposal.is_some()
            || s.publish.is_some()
        {
            return false;
        }
        let Some(t) = s.wiki_tab(w) else {
            return false;
        };
        let e = t.e.read(cx);
        t.e.entity_id() == self.editor
            && t.n.path == self.path
            && !t.opening
            && e.is_editable()
            && t.conflict.is_none()
            && !e.is_composing()
            && e.focus_handle(cx).is_focused(w)
            && e.selections().len() == 1
            && e.selected_range() == (self.at..self.at)
            && ropes_are_instances(e.text(), &self.source)
    }
    pub(super) fn token(&self) -> Arc<()> {
        self.stamp.clone()
    }
}
impl Desk {
    fn wiki_owner(&self, w: &Window) -> Option<WindowId> {
        let h = w.window_handle();
        self.has_window(h).then_some(h.window_id())
    }

    pub(super) fn wiki_popup_open(&self, w: &Window) -> bool {
        self.wiki.popup_in(self.wiki_owner(w)).is_some()
    }

    fn wiki_tab(&self, w: &Window) -> Option<&Tab> {
        let h = w.window_handle();
        if self.has_window(h) {
            self.window_tab(h)
        } else {
            self.tabs.get(self.active).filter(|t| t.popout.is_none())
        }
    }

    pub(crate) fn wiki_link_drafts(&self, query: &Query, from: &str, cx: &App) -> LinkSnapshots {
        // Keep the names-only pass fast. Only the worker reads committed
        // snapshots, after resolving any file qualifier in a fragment query.
        let mut targets = Vec::new();
        if query.is_tag() || query.searches_fragments() || !query.search_term().is_empty() {
            for target in self.tabs.iter().chain(self.linked_sources.values()) {
                if target.n.path == from {
                    continue;
                }
                let text = if target.opening || target.conflict.is_some() {
                    None
                } else if target.committed_dirty(cx) {
                    Some(target.e.read(cx).committed_text().clone())
                } else {
                    continue;
                };
                targets.push((target.n.path.clone(), target.n.rev.clone(), text));
            }
        }
        let mut canvases = Vec::new();
        if query.is_tag() {
            let mut collect = |desk: &Desk| {
                let views = desk.board.iter().chain(
                    desk.split
                        .iter()
                        .chain(desk.grid.branches.iter().map(|(_, pane)| pane))
                        .filter_map(|pane| match pane.file.as_ref()? {
                            pane_file::Preview::Board(view) => Some(view.as_ref()),
                            _ => None,
                        }),
                );
                canvases.extend(views.filter_map(|view| view.tag_input(cx)));
            };
            collect(self);
            for (path, link) in self.files_out.iter() {
                if self.v.is_board(path) {
                    collect(link.view.read(cx));
                }
            }
        }
        LinkSnapshots {
            notes: targets,
            canvases,
        }
    }

    pub(crate) fn confirm_wiki_target(&self, choice: &Choice, cx: &App) -> Option<Choice> {
        // Self-links use the source draft in Choice::valid instead.
        if !(choice.is_alias() || choice.note_fragment()) || choice.source_revision().is_none() {
            return Some(choice.clone());
        }
        let mut targets = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .filter(|t| t.n.path == choice.path);
        let Some(t) = targets.next() else {
            return if choice.is_alias() {
                choice.clone().confirm_alias(None)
            } else {
                choice.clone().confirm_fragment(None)
            };
        };
        let editor = t.e.read(cx);
        if targets.next().is_some()
            || t.opening
            || t.conflict.is_some()
            || editor.is_composing()
            || choice.source_revision() != Some(t.n.rev.as_str())
            || t.popout.is_some_and(|h| !self.has_window(h))
            || self
                .pending_save
                .as_ref()
                .is_some_and(|p| p.contains(t.e.entity_id()))
        {
            return None;
        }
        if choice.is_alias() {
            let header = vault::quick::alias_prefix(editor.committed_text().chars());
            choice.clone().confirm_alias(Some(&header))
        } else {
            let current = t.committed_dirty(cx).then(|| editor.value());
            choice
                .clone()
                .confirm_fragment(current.as_ref().map(|text| text.as_ref()))
        }
    }

    pub(super) fn sync_wiki(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let owner = self.wiki_owner(w);
        if owner.is_none() {
            self.wiki.main_window = Some(w.window_handle());
        }
        if owner.is_none() && !self.wiki.pairs.is_empty() {
            self.wiki
                .pairs
                .retain(|editor, _| self.tabs.iter().any(|t| t.e.entity_id() == *editor));
        }
        if let Some(p) = self.wiki.popup_in(owner)
            && !p.current(self, w, cx)
        {
            *self.wiki.slot(owner) = None
        }
        let Some(editor) = self.wiki.take_dirty(owner) else {
            return;
        };
        let Some(t) = self.wiki_tab(w).filter(|t| t.e.entity_id() == editor) else {
            return;
        };
        let e = t.e.read(cx);
        let r = e.selected_range();
        if !r.is_empty() || e.is_composing() || !e.focus_handle(cx).is_focused(w) {
            return;
        }
        let at = r.start;
        let rope = e.text();
        let start = rope.line_to_byte_idx(rope.byte_to_line_idx(at, LineType::LF), LineType::LF);
        if at == start {
            return;
        }
        let near = rope.ceil_char_boundary(at.saturating_sub(1026)).max(start);
        let prefix = rope.slice(near..at).to_string();
        if !prefix.contains("[[")
            && !prefix
                .rsplit_once('#')
                .is_some_and(|(_, s)| !s.contains(char::is_whitespace))
        {
            return;
        }
        let draft = e.value().to_string();
        let Some(query) = Query::editor(&draft, at) else {
            return;
        };
        let anchor = e.range_to_bounds(&r).map_or_else(
            || {
                point(
                    w.viewport_size().width * 0.4,
                    w.viewport_size().height * 0.4,
                )
            },
            |b| b.bottom_left(),
        );
        let mut popup = Popup {
            editor,
            path: t.n.path.clone(),
            at,
            source: rope.clone(),
            vault: Arc::downgrade(&self.v),
            generation: Arc::new(()),
            stamp: Arc::new(()),
            serial: next_serial(),
            task: None,
            query: query.clone(),
            anchor,
            list: Default::default(),
            selected: 0,
            wheel: 0.,
            navigated: false,
            pending: true,
        };
        if !popup.current(self, w, cx) {
            return;
        }
        let token = Arc::downgrade(&popup.generation);
        let vault = self.v.clone();
        let from = t.n.path.clone();
        let rules = self.workspace.search.excluded.clone();
        let cache = self.wiki.cache.clone();
        let mut targets = self.wiki_link_drafts(&query, &from, cx);
        let draft = Arc::new(draft);
        popup.task = Some(cx.spawn(async move |this, cx| {
            for (q, pending) in query
                .first_pass()
                .into_iter()
                .map(|q| (q, true))
                .chain(std::iter::once((query, false)))
            {
                let (v, from, draft, cache, flag, rules) = (
                    vault.clone(),
                    from.clone(),
                    draft.clone(),
                    cache.clone(),
                    token.clone(),
                    rules.clone(),
                );
                let snapshots = if pending {
                    LinkSnapshots::default()
                } else {
                    std::mem::take(&mut targets)
                };
                let list = cx
                    .background_executor()
                    .spawn(async move {
                        let rules = vault::Exclusions::parse(&rules).unwrap_or_default();
                        let cache = snapshots.apply(cache, &q, &flag);
                        cache.complete(&v, &from, &draft, &q, &rules, || flag.strong_count() == 0)
                    })
                    .await;
                if this
                    .update(cx, |s, cx| {
                        if !s
                            .wiki
                            .popup_in(owner)
                            .is_some_and(|p| token.ptr_eq(&Arc::downgrade(&p.generation)))
                        {
                            return false;
                        }
                        let Some(p) = s.wiki.slot(owner).as_mut() else {
                            return false;
                        };
                        if p.query.is_tag() && !pending && list.choices.is_empty() {
                            *s.wiki.slot(owner) = None;
                            cx.notify();
                            return false;
                        }
                        // Keep the user's choice across the names-only to full index transition.
                        // A matching label alone may represent a different destination.
                        let chosen = p.list.choices.get(p.selected).filter(|_| p.navigated);
                        let found = chosen.and_then(|c| {
                            list.choices.iter().position(|row| {
                                row.path == c.path && row.link == c.link && row.label == c.label
                            })
                        });
                        p.navigated = found.is_some();
                        p.selected = found.unwrap_or(0);
                        p.list = list;
                        p.wheel = 0.;
                        p.stamp = Arc::new(());
                        p.serial = next_serial();
                        p.pending = pending;
                        cx.notify();
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    return;
                }
            }
        }));
        *self.wiki.slot(owner) = Some(popup);
    }
    pub(super) fn accept_wiki(
        &mut self,
        id: usize,
        stamp: &Arc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.try_accept_wiki(id, stamp, w, cx);
    }

    fn try_accept_wiki(
        &mut self,
        id: usize,
        stamp: &Arc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let owner = self.wiki_owner(w);
        let Some(p) = self.wiki.popup_in(owner) else {
            return false;
        };
        if !Arc::ptr_eq(&p.stamp, stamp) || !p.current(self, w, cx) {
            return false;
        }
        let Some(choice) = p.list.choices.get(id) else {
            return false;
        };
        let query = p.query.clone();
        let choice = choice.clone();
        *self.wiki.slot(owner) = None;
        let result = (|| -> Result<(), String> {
            let t = self.wiki_tab(w).ok_or("Редактор закрыт")?;
            let choice = self.confirm_wiki_target(&choice, cx).ok_or_else(|| {
                self.appearance.language.text(
                    "Цель ссылки изменилась · обновите подсказки",
                    "Link target changed · refresh suggestions",
                )
            })?;
            let editor = t.e.clone();
            let draft = editor.read(cx).value();
            if choice.needs_id() && choice.path != t.n.path {
                self.check_target(&choice.path, cx)?;
                if self.v.changed(&t.n.path, &t.n.rev) || !choice.valid(&self.v, &t.n.path, &draft)
                {
                    return Err("Файл изменился · обновите подсказки".into());
                }
                if t.n.text != draft.as_ref() && !self.sync_one_note(editor.entity_id(), w, cx) {
                    return Err(self.status.clone());
                }
            }
            let t = self.wiki_tab(w).ok_or("Редактор закрыт")?;
            let state = editor.read(cx);
            if t.e != editor || state.value() != draft {
                return Err("Редактор изменился".into());
            }
            let mut edit = choice.edit(&self.v, &t.n, &draft, &query, self.workspace.links)?;
            let selections = vec![(edit.cursor..edit.cursor, false)];
            if !state.can_replace_exact_selection_edit(&edit.range, &edit.text, &selections)
                || (edit.pair.is_some() && !state.can_mark_history_step())
            {
                return Err("Не удалось подготовить вставку ссылки".into());
            }
            if query.is_tag() && draft.get(edit.range.clone()) == Some(edit.text.as_str()) {
                editor.update(cx, |e, cx| {
                    e.focus(w, cx);
                    e.set_selected_range(edit.cursor..edit.cursor, cx);
                });
                return Ok(());
            }
            let updates = edit
                .pair
                .as_mut()
                .map(|p| self.toggle_wiki_pair(p, w, cx))
                .transpose()?;
            let key = editor.update(cx, |e, cx| {
                e.focus(w, cx);
                if !e.replace_exact_selection_edit(edit.range, edit.text, selections, w, cx) {
                    return Err("Редактор отказал во вставке ссылки".to_owned());
                }
                Ok(updates.is_some().then(|| e.mark_history_step()).flatten())
            })?;
            if query.is_tag() {
                self.wiki.accepted_tag = Some((editor.entity_id(), editor.read(cx).text().clone()));
            }
            if let Some(notes) = updates {
                if let (Some(key), Some(pair)) = (key, edit.pair) {
                    let pairs = self.wiki.pairs.entry(editor.entity_id()).or_default();
                    pairs.retain(|(key, _)| key.strong_count() > 0);
                    pairs.push((key, pair));
                }
                self.install_pair(notes, cx)
            }
            self.preview_draft(&editor, cx);
            self.checkpoint(cx);
            Ok(())
        })();
        let ok = result.is_ok();
        if let Err(e) = result {
            self.status = e
        }
        cx.notify();
        ok
    }
    fn check_target(&self, path: &str, cx: &App) -> vault::Result<Option<&Tab>> {
        let mut tabs = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .filter(|t| t.n.path == path);
        let Some(t) = tabs.next() else {
            return Ok(None);
        };
        let e = t.e.read(cx);
        if tabs.next().is_some()
            || t.conflict.is_some()
            || t.opening
            || t.popout.is_some_and(|h| !self.has_window(h))
            || self
                .pending_save
                .as_ref()
                .is_some_and(|p| p.contains(t.e.entity_id()))
            || e.is_composing()
            || e.value().as_ref() != t.n.text.as_str()
            || self.v.changed(path, &t.n.rev)
        {
            return Err(format!("Проверьте изменения в {path}"));
        }
        Ok(Some(t))
    }
    fn toggle_wiki_pair(
        &self,
        pair: &mut vault::block_links::Pair,
        w: &mut Window,
        cx: &mut App,
    ) -> vault::Result<(vault::Note, vault::Note)> {
        let Some(t) = self.check_target(pair.target(), cx)? else {
            return pair.toggle(&self.v);
        };
        // Acquire the destination window before either file changes.
        let mut write = |window: &mut Window, app: &mut App| {
            let notes = pair.toggle(&self.v)?;
            t.e.update(app, |e, cx| {
                reload::replace(e, &t.n.text, &notes.1.text, window, cx)
            });
            Ok(notes)
        };
        if t.popout.is_none() && self.wiki_owner(w).is_some() {
            if self
                .tabs
                .get(self.active)
                .is_some_and(|active| active.e.read(cx).is_composing())
            {
                return Err("Завершите ввод в главном окне".into());
            }
            let main = self.wiki.main_window.ok_or("Главное окно недоступно")?;
            main.update(cx, |_, window, cx| write(window, cx))
                .map_err(|_| "Главное окно недоступно".to_owned())?
        } else {
            self.in_note_window(t, w, cx, write)
        }
    }
    fn install_pair(
        &mut self,
        (source, target): (vault::Note, vault::Note),
        cx: &mut Context<Self>,
    ) {
        let mut status = format!("{} · {}", source.path, target.path);
        for t in self.tabs.iter_mut().chain(self.linked_sources.values_mut()) {
            if t.n.path == target.path {
                t.outline.clear_restore();
                t.window_selection = None;
                t.n = target.clone();
                if let Some(message) = t.retire_after_edit(&self.v) {
                    status.push_str(&format!(" · {message}"));
                }
            } else if t.n.path == source.path {
                t.n = source.clone()
            } else {
                continue;
            }
            t.counts = None;
        }
        if let Some(tags) = &mut self.tags {
            tags.update_note(&source);
            tags.update_note(&target)
        }
        self.after_notes_changed([source.path, target.path].into(), cx);
        self.status = status
    }
    pub(super) fn paired_step(
        &self,
        t: &Tab,
        undo: bool,
        cx: &App,
    ) -> Option<&(Weak<()>, vault::block_links::Pair)> {
        let key = t.e.read(cx).next_history_key(undo)?;
        self.wiki
            .pairs
            .get(&t.e.entity_id())?
            .iter()
            .find(|(tag, _)| tag.ptr_eq(&key))
    }
    pub(super) fn local_link_history(
        &mut self,
        id: EntityId,
        undo: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let t = self
            .wiki_tab(w)
            .filter(|t| t.e.entity_id() == id)
            .ok_or("Выберите исходную заметку")?;
        let (key, pair) = self
            .paired_step(t, undo, cx)
            .ok_or("Следующий шаг истории не является парной вставкой ссылки")?;
        let state = t.e.read(cx);
        if t.opening
            || t.conflict.is_some()
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.pending_save.as_ref().is_some_and(|p| p.contains(id))
            || state.is_composing()
            || !state.is_editable()
            || self.wiki_owner(w).is_none()
                && (self.preview() || self.special_view() || self.graph.is_some())
            || pair.applied() != undo
            || !pair.matches_source(&self.v, &t.n, &state.value(), undo)
            || self.v.changed(&t.n.path, &t.n.rev)
        {
            return Err("Проверьте исходную заметку и дождитесь завершения сохранения".into());
        }
        let editor = t.e.clone();
        let key = key.clone();
        let destination = pair.target().to_owned();
        if !editor.update(cx, |e, cx| e.replay_marked_step(&key, undo, w, cx)) {
            return Err("История редактора изменилась".into());
        }
        // Both directions of this step now belong only to the source editor.
        // Leave the destination alone even if it is closed, deleted or dirty.
        if let Some(pairs) = self.wiki.pairs.get_mut(&id) {
            pairs.retain(|(tag, _)| !tag.ptr_eq(&key) && tag.strong_count() > 0);
            if pairs.is_empty() {
                self.wiki.pairs.remove(&id);
            }
        }
        editor.update(cx, |e, cx| e.focus(w, cx));
        self.preview_draft(&editor, cx);
        self.status = format!(
            "{} · {destination}",
            self.appearance.language.text(
                "Изменена только ссылка. Целевая заметка не затронута",
                "Only the link changed. Destination untouched",
            )
        );
        cx.notify();
        Ok(())
    }
    pub(super) fn paired_history_destination(
        &self,
        t: &Tab,
        undo: bool,
        cx: &App,
    ) -> vault::Result<Option<&str>> {
        let Some((_, pair)) = self.paired_step(t, undo, cx) else {
            return Ok(None);
        };
        let state = t.e.read(cx);
        if pair.applied() != undo || !pair.matches_source(&self.v, &t.n, &state.value(), undo) {
            return Err("Исходная заметка изменилась".into());
        }
        self.check_target(pair.target(), cx)?;
        pair.check_destination(&self.v)?;
        Ok(Some(pair.target()))
    }
    pub(super) fn wiki_history(&mut self, undo: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.replay_wiki_history(undo, true, w, cx);
    }

    pub(super) fn replay_wiki_history(
        &mut self,
        undo: bool,
        capture: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(t) = self.wiki_tab(w) else {
            return false;
        };
        let editor = t.e.clone();
        let id = editor.entity_id();
        let state = editor.read(cx);
        if (self.wiki_owner(w).is_none() && self.preview()) || !state.focus_handle(cx).is_focused(w)
        {
            return false;
        }
        let Some(key) = state.next_history_key(undo) else {
            return false;
        };
        let Some(pairs) = self.wiki.pairs.get(&id) else {
            return false;
        };
        let Some(index) = pairs.iter().position(|(tag, _)| tag.ptr_eq(&key)) else {
            return false;
        };
        // This step owns two files. Do not let the editor pop its stack until
        // both revision-checked writes have succeeded.
        if capture {
            cx.stop_propagation();
        }
        let state = editor.read(cx);
        let pair = &pairs[index].1;
        if pair.applied() != undo
            || !state.is_editable()
            || state.is_composing()
            || t.conflict.is_some()
            || t.opening
            || !pair.matches_source(&self.v, &t.n, &state.value(), undo)
        {
            self.status = "Проверьте исходную заметку перед изменением ссылки".into();
            cx.notify();
            return false;
        }
        let dirty = state.value().as_ref() != t.n.text.as_str();
        let mut pairs = self.wiki.pairs.remove(&id).unwrap();
        let pair = &mut pairs[index].1;
        let result = (|| -> vault::Result<_> {
            if dirty || self.pending_save.as_ref().is_some_and(|p| p.contains(id)) {
                self.check_target(pair.target(), cx)?;
                pair.check_destination(&self.v)?;
                if !self.sync_one_note(id, w, cx) {
                    return Err(self.status.clone());
                }
                let t = self
                    .wiki_tab(w)
                    .filter(|t| t.e == editor)
                    .ok_or("Редактор закрыт")?;
                let state = editor.read(cx);
                if !state
                    .next_history_key(undo)
                    .is_some_and(|next| next.ptr_eq(&key))
                    || !pair.matches_source(&self.v, &t.n, &state.value(), undo)
                {
                    return Err("История редактора изменилась".into());
                }
            }
            self.toggle_wiki_pair(pair, w, cx)
        })();
        self.wiki.pairs.insert(id, pairs);
        let applied = match result {
            Ok(notes) => {
                let replayed = editor.update(cx, |e, cx| e.replay_marked_step(&key, undo, w, cx));
                self.install_pair(notes, cx);
                if replayed {
                    self.preview_draft(&editor, cx);
                    self.checkpoint(cx);
                } else {
                    self.status = "Файлы изменены · проверьте историю редактора".into();
                }
                replayed
            }
            Err(e) => {
                let hint = if undo {
                    self.appearance.language.text(
                        "Отменить вставку ссылки только в этой заметке",
                        "Undo link insertion in this note only",
                    )
                } else {
                    self.appearance.language.text(
                        "Вернуть ссылку без создания ID в другой заметке",
                        "Redo link without creating a block ID in the other note",
                    )
                };
                self.status = format!(
                    "{e} · {} → {hint}",
                    self.appearance
                        .language
                        .text("Меню редактора", "Editor menu")
                );
                false
            }
        };
        cx.notify();
        applied
    }
    pub(super) fn wiki_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let owner = self.wiki_owner(w);
        let Some(p) = self.wiki.popup_in(owner) else {
            return false;
        };
        if !p.current(self, w, cx) {
            *self.wiki.slot(owner) = None;
            return false;
        }
        let key = &event.keystroke;
        if key.modifiers.control
            || key.modifiers.platform
            || key.modifiers.alt
            || key.modifiers.shift
        {
            return false;
        }
        self.wiki_action(key.key.as_str(), w, cx)
    }
    pub(super) fn wiki_action(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let owner = self.wiki_owner(w);
        let Some(p) = self.wiki.popup_in(owner) else {
            return false;
        };
        if !p.current(self, w, cx) {
            return false;
        }
        let len = p.list.choices.len();
        let selected = p.selected;
        match key {
            "escape" => *self.wiki.slot(owner) = None,
            "home" | "end" if len > 0 => {
                self.wiki
                    .slot(owner)
                    .as_mut()
                    .unwrap()
                    .highlight(if key == "home" { 0 } else { len - 1 });
            }
            "pageup" | "pagedown" if len > 0 => {
                let p = self.wiki.slot(owner).as_mut().unwrap();
                p.wheel = 0.;
                p.turn(key == "pagedown", page::capacity(w));
            }
            "up" | "down" if len > 0 => {
                let delta = if key == "down" { 1 } else { len - 1 };
                self.wiki
                    .slot(owner)
                    .as_mut()
                    .unwrap()
                    .highlight((selected + delta) % len);
            }
            "enter" if p.enter_in_editor() => {
                *self.wiki.slot(owner) = None;
                cx.notify();
                return false;
            }
            "enter" | "tab" if len > 0 => {
                let stamp = p.token();
                self.accept_wiki(selected, &stamp, w, cx)
            }
            _ => return false,
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
        true
    }
    pub(super) fn wiki_view(&self, p: &Popup, w: &Window, cx: &Context<Self>) -> impl IntoElement {
        self.wiki_view_for(p, w, cx, Self::accept_wiki, Self::scroll_wiki)
    }

    pub(super) fn wiki_view_for<T: 'static>(
        &self,
        p: &Popup,
        w: &Window,
        cx: &Context<T>,
        accept: fn(&mut T, usize, &Arc<()>, &mut Window, &mut Context<T>),
        turn: fn(&mut T, Motion, &Arc<()>, &mut Window, &mut Context<T>),
    ) -> impl IntoElement + use<T> {
        let hover = self.selected();
        let lang = self.appearance.language;
        let size = w.viewport_size();
        let page = page::capacity(w);
        let visible = p.visible(page);
        let stamp = p.token();
        let mut list = div()
            .id("wikilinks")
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, w, cx| {
                cx.stop_propagation();
                let delta = f32::from(e.delta.pixel_delta(px(48.)).y);
                if delta != 0. {
                    turn(s, Motion::Wheel(delta), &stamp, w, cx);
                }
            }))
            .occlude()
            .flex()
            .flex_col()
            .p_1()
            .gap_1()
            .w(px(360.).min((size.width - px(12.)).max(px(1.))))
            .bg(self.panel())
            .border_1()
            .border_color(hover)
            .rounded_lg()
            .shadow_lg()
            .text_sm();
        let start = visible.start;
        for (i, c) in p.list.choices.iter().enumerate().skip(start).take(page) {
            let token = p.token();
            let caption = page::Caption::new(c, &p.query, lang);
            let row_label = format!("{} · {}", c.label, caption.detail);
            let (title, detail) = picker::QuickLabel::paint_fields(
                &c.label,
                &caption.detail,
                &caption.title_marks,
                &caption.detail_marks,
                self.appearance.light,
            );
            list = list.child(
                div()
                    .id(("wiki", i))
                    .role(Role::Button)
                    .aria_label(row_label.clone())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(row_label.clone()).build(w, cx)
                    })
                    .px_2()
                    .py_1()
                    .flex()
                    .flex_col()
                    .rounded_md()
                    .cursor_pointer()
                    .when(i == p.selected, |d| d.bg(hover))
                    .hover(move |d| d.bg(hover))
                    .child(div().truncate().child(title))
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(self.accent())
                            .child(detail),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            w.prevent_default();
                            accept(s, i, &token, w, cx)
                        }),
                    ),
            );
        }
        let help = if p.list.choices.is_empty() {
            if p.pending {
                if p.query.is_tag() {
                    lang.text("Поиск тегов…", "Searching tags…")
                } else {
                    lang.text("Поиск ссылок…", "Searching links…")
                }
            } else {
                lang.text("Совпадений нет · Esc", "No matches · Esc")
            }
            .into()
        } else if p.list.more {
            format!(
                "{} / {} · {} {} · {}",
                p.selected + 1,
                p.list.choices.len(),
                lang.text("всего", "total"),
                p.list.matched,
                lang.text("Уточните запрос", "Narrow search")
            )
        } else {
            format!(
                "{} / {}{}   ↑ ↓   {}  {}   Esc  {}",
                p.selected + 1,
                p.list.choices.len(),
                if p.pending { "…" } else { "" },
                if p.enter_in_editor() { "Tab" } else { "Enter" },
                lang.text("Вставить", "Insert"),
                lang.text("Закрыть", "Close")
            )
        };
        let mut footer =
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .px_1()
                .text_color(self.accent())
                .child(
                    div()
                        .id("wiki-page-help")
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(lang.text(
                    "Home / End  Первая или последняя строка · PgUp / PgDn  По страницам",
                    "Home / End  First or last result · PgUp / PgDn  Change page")).build(w,cx)
                        })
                        .child(help),
                );
        if p.list.choices.len() > page {
            for (forward, enabled, glyph, hint) in [
                (
                    false,
                    visible.start > 0,
                    "‹",
                    lang.text("Предыдущая страница · PgUp", "Previous page · PgUp"),
                ),
                (
                    true,
                    visible.end < p.list.choices.len(),
                    "›",
                    lang.text("Следующая страница · PgDn", "Next page · PgDn"),
                ),
            ] {
                let stamp = p.token();
                footer = footer.child(
                    div()
                        .id(("wiki-page", usize::from(forward)))
                        .role(Role::Button)
                        .aria_label(hint)
                        .rounded_sm()
                        .px_2()
                        .text_base()
                        .child(glyph)
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                        })
                        .when(!enabled, |b| b.opacity(0.35))
                        .when(enabled, |b| b.cursor_pointer().hover(move |d| d.bg(hover)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                w.prevent_default();
                                if enabled {
                                    turn(s, Motion::Page(forward), &stamp, w, cx);
                                }
                            }),
                        ),
                );
            }
        }
        list = list.child(footer);
        let anchor = self
            .wiki_tab(w)
            .and_then(|t| t.e.read(cx).range_to_bounds(&(p.at..p.at)))
            .map_or(p.anchor, |b| b.bottom_left());
        let height = px(38. + p.list.choices.len().min(page) as f32 * 49.);
        let y = if anchor.y + height > w.viewport_size().height && anchor.y > height {
            anchor.y - height - px(24.)
        } else {
            anchor.y + px(4.)
        };
        anchored()
            .position(point(anchor.x, y))
            .snap_to_window_with_margin(px(6.))
            .child(list)
    }
}
