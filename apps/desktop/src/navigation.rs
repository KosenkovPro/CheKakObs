use super::*;
pub(crate) mod forget;
mod in_place;
pub(crate) mod trail;
use gpui_component::menu::PopupMenu;
use std::rc::Rc;
use trail::Outcome;

pub(crate) struct BlockQuery {
    pub query: String,
    pub message: String,
}

pub(crate) enum FragmentJump {
    Line(u32),
    Choose(BlockQuery),
}

pub(crate) fn fragment_destination(
    text: &str,
    link: &str,
    lang: vault::UiLanguage,
) -> vault::Result<FragmentJump> {
    let resolution = vault::resolve_fragment(text, link);
    if let vault::FragmentResolution::DuplicateBlock(rows) = &resolution
        && let Some(marker) = rows
            .first()
            .and_then(|&row| text.lines().nth(row))
            .and_then(|line| line.split_whitespace().next_back())
    {
        let reason = resolution.into_range(lang).unwrap_err();
        return Ok(FragmentJump::Choose(BlockQuery {
            query: format!("id:{marker}"),
            message: format!("{reason} · {link}"),
        }));
    }
    resolution
        .into_range(lang)
        .map(|rows| FragmentJump::Line(rows.start as u32))
        .map_err(|reason| format!("{reason} · {link}"))
}

struct HistoryOwner {
    vault: std::sync::Weak<()>,
    group: std::sync::Weak<()>,
    editor: Option<EntityId>,
}

impl PartialEq for HistoryOwner {
    fn eq(&self, other: &Self) -> bool {
        self.vault.ptr_eq(&other.vault)
            && self.group.ptr_eq(&other.group)
            && self.editor == other.editor
    }
}

struct VisitMenu {
    pane: PaneTarget,
    owner: HistoryOwner,
    back: bool,
    entries: Vec<vault::Visit>,
}

impl VisitMenu {
    fn current(&self, desk: &Desk) -> bool {
        Self::source(desk, self.pane, self.back)
            .is_some_and(|(owner, entries)| owner == self.owner && entries == self.entries)
    }

    fn source(
        desk: &Desk,
        pane: PaneTarget,
        back: bool,
    ) -> Option<(HistoryOwner, &[vault::Visit])> {
        let identity = |group: &Arc<()>, editor| HistoryOwner {
            vault: Arc::downgrade(&desk.vault_session),
            group: Arc::downgrade(group),
            editor,
        };
        if pane == PaneTarget::Active {
            if desk.web.active.is_some() {
                return None;
            }
            let editor = if let Some(link) = desk.selected_link(false) {
                Some(link.editor().map_or(link.source, |e| e.entity_id()))
            } else {
                desk.tabs.get(desk.active).map(|t| t.e.entity_id())
            };
            let owner = identity(&desk.main_links[0].group, editor);
            return Some((owner, if back { &desk.back } else { &desk.ahead }));
        }
        let p = pane.pane(desk)?;
        Some((
            identity(
                if pane == PaneTarget::Secondary {
                    &desk.main_links[1].group
                } else {
                    &p.branch_links.group
                },
                Some(p.mirror.entity_id()),
            ),
            if back { &p.state.back } else { &p.state.ahead },
        ))
    }

    fn choose(
        &self,
        s: &mut Desk,
        distance: usize,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Outcome {
        if s.review.is_some()
            || s.move_progress.is_some()
            || s.file_host.is_some()
            || s.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return Outcome::Unchanged;
        }
        let moved = if !self.current(s)
            || !self.pane.focus(s, w, cx)
            || (if self.back { &s.back } else { &s.ahead }) != &self.entries
        {
            s.status = "История изменилась · откройте меню снова".into();
            Outcome::Unchanged
        } else {
            s.travel_to(self.back, distance, w, cx)
        };
        cx.notify();
        moved
    }
}

pub(super) fn step_in_place(d: &mut Desk, pane: PaneTarget, back: bool, cx: &mut Context<Desk>) {
    let Some((owner, entries)) = VisitMenu::source(d, pane, back) else {
        return;
    };
    let menu = VisitMenu {
        pane,
        back,
        owner,
        entries: entries.to_vec(),
    };
    if menu.in_place(d, 0, cx).is_err() {
        d.status = d
            .appearance
            .language
            .text(
                "Переход без переключения доступен в той же версии открытой заметки",
                "Stay in the same revision of the open note to navigate without switching groups",
            )
            .into();
        cx.notify();
    }
}

pub(super) fn next_visit(desk: &Desk, pane: PaneTarget, back: bool) -> Option<&str> {
    let entries = if pane == PaneTarget::Active {
        if back { &desk.back } else { &desk.ahead }
    } else {
        VisitMenu::source(desk, pane, back)?.1
    };
    entries.last().map(|visit| visit.path())
}

pub(super) fn visit_menu(
    mut menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    pane: PaneTarget,
    back: bool,
    w: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(owner) = desk.upgrade() else {
        return menu;
    };
    let s = owner.read(cx);
    let Some((id, entries)) = VisitMenu::source(s, pane, back) else {
        return menu;
    };
    if entries.is_empty() {
        return menu.label(s.appearance.language.text("Нет переходов", "No history"));
    }
    let snapshot = Rc::new(VisitMenu {
        pane,
        owner: id,
        back,
        entries: entries.to_vec(),
    });
    menu = menu
        .min_w(px(220.))
        .max_w(px(460.))
        .max_h(px(420.))
        .scrollable(true);
    let mut previews = trail::Previews::new(s);
    for (distance, entry) in entries.iter().rev().enumerate() {
        let desk = desk.clone();
        let choice = snapshot.clone();
        menu = menu.item(
            visit_item(
                distance,
                &trail::Point::from_visit(entry),
                &mut previews,
                s.accent(),
                cx,
            )
            .on_click(move |event, w, cx| {
                let _ = desk.update(cx, |s, cx| {
                    if event.modifiers().alt && s.workspace.page_preview {
                        if choice.current(s)
                            && let Some(entry) = choice.entries.iter().rev().nth(distance)
                        {
                            let target = trail::Point::from_visit(entry).preview();
                            let _ = s.preview_visit(target, None, w, cx);
                        }
                    } else {
                        choice.choose(s, distance, w, cx);
                    }
                });
            }),
        );
    }
    let lang = s.appearance.language;
    let local = in_place::Local::capture(s, pane, cx);
    let labels = entries
        .iter()
        .rev()
        .enumerate()
        .map(|(i, v)| forget::label(i, &trail::Point::from_visit(v), lang))
        .collect();
    if let Some(local) = local {
        menu = in_place::menu(menu, desk.clone(), snapshot.clone(), local, lang, w, cx);
    }
    let desk = desk.clone();
    forget::menu(menu, back, labels, lang, w, cx, move |action, cx| {
        let _ = desk.update(cx, |d, cx| {
            if action_blocked(d, cx) || snapshot.forget(action, d, cx).is_err() {
                d.status = lang
                    .text(
                        "Откройте историю переходов заново",
                        "Reopen navigation history",
                    )
                    .into();
                cx.notify();
            }
        });
    })
}

pub(crate) fn action_blocked(d: &Desk, cx: &App) -> bool {
    d.jump_busy(cx) || d.mcp_dialog_open() || d.file_host.is_some() || cx.has_active_drag()
}

pub(crate) fn visit_item(
    distance: usize,
    point: &trail::Point<'_>,
    previews: &mut trail::Previews<'_>,
    accent: Rgba,
    cx: &App,
) -> PopupMenuItem {
    let path = point.path.strip_suffix(".md").unwrap_or(point.path);
    let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
    let name = name.to_owned();
    let parent = parent.to_owned();
    let mut label = String::new();
    if point.linked.is_some() {
        label.push_str(" · ↗");
    }

    let mut snippet = String::new();
    let lang = previews.language();
    let reading = point.view.is_some_and(|v| v.reading == Some(true));
    if let Some(location) = previews.line(point, cx) {
        label.push_str(&format!(" · {} {}", lang.text("стр.", "Ln"), location.line));
        if !reading {
            label.push_str(&format!(":{}", location.column_utf16));
        }
        snippet = location.snippet;
    }
    if reading {
        label.push_str(lang.text(" · чтение", " · reading"))
    }

    let full = format!("{path}{label}");
    let hint = if snippet.is_empty() {
        full.clone()
    } else {
        format!("{full}\n{snippet}")
    };

    let hint = if previews.preview_enabled() {
        format!("{hint}\n{}", previews.preview_hint())
    } else {
        hint
    };
    let accessible = hint.clone();
    PopupMenuItem::element(move |_, _| {
        let hint = hint.clone();
        let row = div()
            .id(("history-row", distance))
            .flex()
            .items_center()
            .gap_2()
            .w(px(340.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(name.clone()))
                    .when(!snippet.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_xs()
                                .opacity(0.7)
                                .child(snippet.clone()),
                        )
                    }),
            )
            .when(!parent.is_empty(), |d| {
                d.child(
                    div()
                        .max_w(px(95.))
                        .truncate()
                        .text_xs()
                        .child(parent.clone()),
                )
            })
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(accent)
                    .child(label.trim_start_matches(" · ").to_owned()),
            )
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx));
        #[cfg(all(test, windows))]
        let row = smoke::visit_menu::probe(row, distance);
        row
    })
    .accessibility_label(accessible)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkOpen {
    Current,
    Beside,
    Split,
    Below,
    Window,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct LinkPlaces {
    pub beside: bool,
    pub split: bool,
    pub window: bool,
}

impl LinkPlaces {
    pub fn allows(self, mode: LinkOpen) -> bool {
        match mode {
            LinkOpen::Current => true,
            LinkOpen::Beside => self.beside,
            LinkOpen::Split | LinkOpen::Below => self.split,
            LinkOpen::Window => self.window,
        }
    }
}

impl Desk {
    pub(crate) fn link_places(&self, from: &str, target: &str) -> LinkPlaces {
        if !crate::sidebar::link_menu::internal_target(target) {
            return LinkPlaces::default();
        }
        // Match dispatch precedence when both file.ext and file.ext.md exist.
        match self.v.file_target(from, target) {
            Some(Ok(file)) => {
                let (kind, path) = file.destination();
                LinkPlaces {
                    beside: self.can_open_document_tab(&path),
                    split: LinkOpen::supports_split(kind) && self.can_split_quick_file(&path),
                    window: self.can_window_document(kind, &path),
                }
            }
            Some(Err(_)) => {
                let paths = self.v.navigation_paths(from, target);
                if paths.len() < 2 {
                    return LinkPlaces::default();
                }
                // Do not advertise a destination that a row cannot honor.
                let mut places = LinkPlaces {
                    beside: true,
                    split: true,
                    window: true,
                };
                for path in paths {
                    let Ok((_, kind)) = self.v.selected_file_link(from, target, &path) else {
                        return LinkPlaces::default();
                    };
                    places.beside &= self.can_open_document_tab(&path);
                    places.split &=
                        LinkOpen::supports_split(kind) && self.can_split_quick_file(&path);
                    places.window &= self.can_window_document(kind, &path);
                    if !places.window && !places.split && !places.beside {
                        break;
                    }
                }
                places
            }
            None => {
                let note = self.v.resolve(from, target).is_some();
                LinkPlaces {
                    beside: note,
                    split: note,
                    window: note,
                }
            }
        }
    }

    pub(crate) fn can_window_document(&self, kind: vault::FileKind, path: &str) -> bool {
        use vault::{FileKind, LocalMedia};
        if self.file_openings.contains_key(path) {
            return false;
        }
        match kind {
            FileKind::Note => self.v.contains_note(path),
            FileKind::Base => self.workspace.bases && self.v.is_base(path),
            FileKind::Canvas => self.workspace.canvas && self.v.is_board(path),
            FileKind::Pdf => self.v.local_media(path) == Some(LocalMedia::Pdf),
            FileKind::Audio => self.v.local_media(path) == Some(LocalMedia::Audio),
            FileKind::Video => self.v.local_media(path) == Some(LocalMedia::Video),
            FileKind::Image => self.v.local_media(path) == Some(LocalMedia::Picture),
            FileKind::Csv | FileKind::MissingNote => false,
        }
    }

    pub(crate) fn checked_link_command(
        &self,
        from: String,
        target: String,
        destination: Option<&str>,
    ) -> Result<Cmd, &'static str> {
        let mode = match destination.unwrap_or("current") {
            "current" => LinkOpen::Current,
            "tab" => LinkOpen::Beside,
            "window" => LinkOpen::Window,
            "split" => LinkOpen::Split,
            "below" => LinkOpen::Below,
            _ => return Err("Unknown destination"),
        };
        if mode != LinkOpen::Current && !self.link_places(&from, &target).allows(mode) {
            return Err("Link destination unavailable. Refresh the link.");
        }
        Ok(mode.command(from, target))
    }
}

impl LinkOpen {
    pub(crate) fn supports_tab(kind: vault::FileKind) -> bool {
        Self::supports_split(kind)
    }

    pub(crate) fn supports_split(kind: vault::FileKind) -> bool {
        use vault::FileKind::*;
        matches!(kind, Note | Canvas | Base | Pdf | Video | Audio | Image)
    }

    pub(crate) fn supports_window(kind: vault::FileKind) -> bool {
        Self::supports_split(kind)
    }

    pub(crate) fn property_modifiers(
        kind: vault::FileKind,
        pane: Option<&str>,
    ) -> Option<Modifiers> {
        let mut m = Modifiers::default();
        match pane {
            None | Some("default") => {}
            Some("tab") if Self::supports_tab(kind) => m.control = true,
            Some("split") if Self::supports_split(kind) => {
                m.control = true;
                m.alt = true;
            }
            Some("window") if Self::supports_window(kind) => {
                m.control = true;
                m.alt = true;
                m.shift = true;
            }
            _ => return None,
        }
        Some(m)
    }

    pub(crate) fn from_modifiers(m: Modifiers, editing: bool) -> Self {
        if crate::hotkeys::primary(m) {
            if m.alt && m.shift {
                return Self::Window;
            }
            if m.alt {
                return Self::Split;
            }
            if m.shift || !editing {
                return Self::Beside;
            }
        }
        Self::Current
    }

    pub(crate) fn command(self, from: String, target: String) -> Cmd {
        match self {
            Self::Current => Cmd::Link(from, target),
            Self::Beside => Cmd::LinkBeside(from, target),
            Self::Split => Cmd::SplitLink(from, target, false),
            Self::Below => Cmd::SplitLink(from, target, true),
            Self::Window => Cmd::WindowLink(from, target),
        }
    }
}

impl Cmd {
    pub(crate) fn property_below(from: String, link: vault::properties::PropertyLink) -> Self {
        if link.daily.is_some() {
            Self::FollowSplit(link.path, String::new(), true)
        } else {
            Self::SplitLink(from, link.target, true)
        }
    }

    pub(crate) fn property_link(
        from: String,
        link: vault::properties::PropertyLink,
        m: Modifiers,
    ) -> Self {
        if let Some(date) = link.daily {
            if link.kind == vault::FileKind::MissingNote {
                return Self::PrepareDaily(date, link.path);
            }
            return if crate::hotkeys::primary(m) {
                if m.alt && m.shift {
                    Self::FollowWindow(link.path, String::new())
                } else if m.alt {
                    Self::FollowSplit(link.path, String::new(), false)
                } else {
                    Self::FollowBeside(link.path, String::new())
                }
            } else {
                Self::Follow(link.path, String::new())
            };
        }
        if link.kind == vault::FileKind::MissingNote {
            Self::PrepareMissingNote(from, link.target, link.path)
        } else {
            Self::clicked_link(from, link.target, m, false)
        }
    }

    pub(super) fn clicked_link(from: String, target: String, m: Modifiers, editing: bool) -> Self {
        LinkOpen::from_modifiers(m, editing).command(from, target)
    }
}

impl Desk {
    pub(super) fn mode(&mut self, c: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(c, Cmd::Palette) && !self.workspace.palette {
            return;
        }
        if matches!(c, Cmd::Quick | Cmd::Palette) {
            self.start_picker(
                if matches!(c, Cmd::Quick) {
                    picker::Mode::Quick
                } else {
                    picker::Mode::Palette
                },
                w,
                cx,
            );
            return;
        }
        let selected = if matches!(c, Cmd::SearchPane) {
            None
        } else if let Some(target) = self.focused_link_target(w, cx) {
            self.pane_link(target).and_then(|link| link.editor())
        } else if !self.preview() && !self.special_view() {
            self.tabs.get(self.active).map(|t| t.e.clone())
        } else {
            None
        }
        .filter(|editor| editor.read(cx).focus_handle(cx).is_focused(w))
        .and_then(|editor| search_panel::selected_query(&editor, false, cx).map(|s| s.query));
        let parked = self
            .parked_query
            .take()
            .filter(|_| self.q.read(cx).value().is_empty());
        self.search_open = true;
        let selected = selected
            .or_else(|| {
                if matches!(c, Cmd::Search)
                    && self.preview()
                    && !self.special_view()
                    && self.graph.is_none()
                    && self.view_focus.is_focused(w)
                    && self.tabs.get(self.active).is_some_and(|t| {
                        t.reading && t.popout.is_none() && self.embeds.media_ready(t, cx)
                    })
                {
                    self.reader_selection.query(
                        &self.embeds.sources,
                        &self.page,
                        &self.selection_hidden(&self.page),
                    )
                } else {
                    None
                }
            })
            .or(parked);
        self.bookmarks = false;
        self.left = true;
        self.q.update(cx, |q, cx| {
            if let Some(text) = selected {
                q.set_value(text, w, cx)
            }
            q.focus(w, cx);
            q.select_all(w, cx)
        });
        cx.notify()
    }
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_from(self.v.clone(), cx);
    }
    pub(super) fn refresh_from(&mut self, v: Arc<Vault>, cx: &mut Context<Self>) {
        self.refresh_at(v, None, cx)
    }
    fn scroll_to_path(&mut self, target: Option<&String>) {
        let first = self.selection.resolve_first_row(&self.paths);
        if first.is_some() {
            self.tree_cursor.clone_from(&first);
        }
        if let Some(target) = first.as_ref().or(target)
            && let Some(i) = self.paths.iter().position(|p| p == target)
        {
            self.tree_scroll
                .scroll_to_item_strict(i, ScrollStrategy::Center);
        }
    }
    pub(super) fn refresh_at(
        &mut self,
        v: Arc<Vault>,
        target: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if target.is_some() {
            self.pending_tree = None;
        }
        self.pending_hit = None;
        self.begin_search_selection();
        self.results = None;
        self.partial_results = None;
        self.cancel_search.cancel();
        self.cancel_search = Arc::default();
        let cancel = self.cancel_search.clone();
        let case = self.case_sensitive;
        self.query_id += 1;
        let id = self.query_id;
        self.selection
            .refresh(&v, &self.collapsed, !self.term.is_empty());
        cx.notify();
        if self.tree_cache.as_ref().is_some_and(|cache| {
            cache.order != self.explorer_order()
                || cache.show_other_files != self.workspace.show_other_files
                || !cache.matches(&v, &self.collapsed)
        }) {
            self.tree_cache = None;
        }
        if self.term.is_empty() && !self.workspace.files_enabled {
            self.paths = Default::default();
            self.tree_cache = None;
            return;
        }
        if self.term.is_empty()
            && let Some(cache) = &self.tree_cache
        {
            self.paths = cache.paths.clone();
            self.restore_tree_rows();
            self.scroll_to_path(target.as_ref());
            return;
        }
        self.paths = Default::default();
        let source = Arc::downgrade(&v);
        let (term, offset) = (self.term.clone(), self.offset);
        let position = self.current_search_position();
        let viewport = self.search_viewport();
        let collapsed = self.collapsed.clone();
        let index = self.search_index.clone();
        let settings = self.search_preferences();
        let order = self.explorer_order();
        let show_other_files = self.workspace.show_other_files;
        let (tx, rx) = async_channel::bounded(4);
        let task = cx.background_executor().spawn(async move {
            if term.is_empty() {
                let (paths, dates) =
                    v.explorer_with_dates(&collapsed, order, show_other_files, || {
                        cancel.cancelled()
                    });
                (paths, None, collapsed, dates.map(Arc::new))
            } else {
                let results = index.find_panel(
                    &v,
                    vault::SearchRequest::panel(&term, offset, case, &settings)
                        .with_position(position.as_ref())
                        .with_viewport(viewport.as_ref()),
                    &cancel,
                    |page| {
                        if !cancel.cancelled() {
                            let _ = tx.try_send(page.clone());
                        }
                    },
                );
                (
                    results.groups.iter().map(|g| g.path.clone()).collect(),
                    Some(results),
                    collapsed,
                    None,
                )
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok(page) = rx.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if s.query_id != id {
                            return false;
                        }
                        s.partial_results = Some(page);
                        s.sync_search_selection(cx);
                        #[cfg(test)]
                        smoke::received(id, false);
                        cx.notify();
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    return;
                }
            }
            let (paths, results, collapsed, dates) = task.await;
            let _ = this.update(cx, |s, cx| {
                if s.query_id == id {
                    s.paths = std::rc::Rc::new(paths);
                    if results.is_none() {
                        s.tree_cache = Some(tree_selection::Snapshot {
                            show_other_files,
                            source,
                            dates,
                            order,
                            collapsed,
                            paths: s.paths.clone(),
                        });
                        s.restore_tree_rows();
                        s.scroll_to_path(target.as_ref());
                    }
                    s.partial_results = None;
                    s.results = results;
                    if s.follow_search_position(cx) {
                        return;
                    }
                    s.sync_search_selection(cx);
                    #[cfg(test)]
                    smoke::received(id, true);
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub(super) fn editor_visit(&self, target: PaneTarget, cx: &App) -> Option<vault::Visit> {
        if let Some(link) = self.pane_link(target) {
            let mut view = self.duplicate_view(link.source, Some(link), cx)?;
            view.pinned = link.pinned.get();
            return Some(vault::Visit::Linked {
                linked: link.visit_id,
                view: Box::new(view),
            });
        }
        if target != PaneTarget::Active {
            let (tab, pane) = self.split_note(target, cx).ok()?;
            let saved = pane.state.other.iter().find(|v| v.path == tab.n.path)?;
            let mut view = Self::capture_pane_note(tab, pane, saved.pinned, cx);
            view.revision = self
                .v
                .buffer_revision(&tab.n, &pane.mirror.read(cx).value())
                .ok()?;
            return Some(vault::Visit::At(Box::new(view)));
        }
        if self.empty_index().is_some() {
            return None;
        }
        let t = self.tabs.get(self.active)?;
        if self
            .split
            .as_ref()
            .is_some_and(|p| !p.state.current.contains(&t.n.path))
        {
            return None;
        }
        let editor = t.e.read(cx);
        if editor.is_composing() || t.popout.is_some() {
            return Some(vault::Visit::Path(t.n.path.clone()));
        }
        let mut view = t.capture(&t.e, cx);
        view.revision = self.v.buffer_revision(&t.n, &editor.value()).ok()?;
        Some(vault::Visit::At(Box::new(view)))
    }

    pub(super) fn visit(&self, cx: &App) -> Option<vault::Visit> {
        self.editor_visit(PaneTarget::Active, cx)
    }

    pub(super) fn at_note(&self, path: &str) -> bool {
        !self.special_view()
            && self.graph.is_none()
            && self.tabs.get(self.active).is_some_and(|t| t.n.path == path)
    }

    /// The caller already records the previous note on cross-file navigation.
    /// Only add an in-note stop when the jump changes the current position.
    pub(super) fn remember_jump(&mut self, row: u32, force_edit: bool, cx: &App) {
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        let e = t.e.read(cx);
        if e.is_composing()
            || t.popout.is_some()
            || row as usize
                > e.text()
                    .byte_to_line_idx(e.text().len(), ropey::LineType::LF)
        {
            return;
        }
        if self.preview() {
            let scroll = &t.reading_scroll;
            if !force_edit
                && let Some(top) = scroll.at_body_row()
                && self
                    .page
                    .get(top)
                    .is_some_and(|l| l.depth == 0 && l.covers_row(row))
            {
                return;
            }
        } else if e.selections().len() == 1
            && e.selected_range().is_empty()
            && e.cursor_position() == gpui_component::input::Position::new(row, 0)
        {
            return;
        }
        if let Some(old) = self.visit(cx) {
            self.back.push(old);
            self.ahead.clear();
        }
    }

    pub(super) fn finish_jump(
        &mut self,
        path: String,
        row: u32,
        selection: Option<search_navigation::Selection>,
        prepared: Option<Note>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finish_search_jump(
            path,
            row,
            selection,
            prepared.map(PreparedOpen::Note),
            w,
            cx,
        );
    }

    pub(crate) fn finish_search_jump(
        &mut self,
        path: String,
        row: u32,
        selection: Option<search_navigation::Selection>,
        prepared: Option<PreparedOpen>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        let local = self.at_note(&path);
        self.dispatch(Cmd::Open(path.clone()), prepared, w, cx);
        if self.at_note(&path) {
            if self.preview() && selection.as_ref().is_some_and(|s| s.preserve_reading) {
                if local {
                    self.remember_jump(row, false, cx)
                }
                self.jump_in_mode(row, w, cx);
                return;
            }
            let range = selection.map(|s| s.range);
            let editor = self.tabs[self.active].e.clone();
            if local {
                if let Some(r) = &range
                    && !r.is_empty()
                {
                    if !self.preview() && editor.read(cx).selections() == [(r.clone(), false)] {
                        editor.update(cx, |e, cx| {
                            groups::reveal_selection(e, r, cx);
                            e.focus(w, cx)
                        });
                        return;
                    }
                    if let Some(old) = self.visit(cx) {
                        self.back.push(old);
                        self.ahead.clear();
                    }
                } else {
                    self.remember_jump(row, true, cx)
                }
            }
            self.action(Cmd::Jump(row), w, cx);
            if let Some(r) = range {
                editor.update(cx, |e, cx| {
                    groups::reveal_selection(e, &r, cx);
                    e.set_selected_range(r, cx)
                });
            }
        }
    }

    pub(super) fn navigate(&mut self, p: String, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate_prepared(p, false, None, w, cx)
    }
    pub(super) fn navigate_prepared(
        &mut self,
        p: String,
        separate: bool,
        prepared: Option<Note>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = self.visit(cx);
        // Capture the visible origin before preserving an empty tab.
        if separate && self.empty_index().is_some() && self.selected_link(false).is_none() {
            self.empty_tabs.fill(false);
        }
        self.open_prepared(p.clone(), prepared, w, cx);
        if separate && self.at_note(&p) {
            self.ahead.clear();
        }
        if let Some(old) = old
            && (old.path() != p || matches!(old, vault::Visit::Linked { .. }))
            && self.at_note(&p)
        {
            self.back.push(old);
            self.ahead.clear();
        }
    }

    pub(super) fn cursor_command(&self, t: &Tab, mode: LinkOpen, cx: &App) -> vault::Result<Cmd> {
        let e = t.e.read(cx);
        if e.is_composing() || t.opening || t.conflict.is_some() {
            return Err("Завершите ввод или разрешите конфликт заметки".into());
        }
        let link = vault::cursor_link(&e.value(), &e.selections())?;
        let from = t.n.path.clone();
        Ok(mode.command(from, link))
    }

    pub(super) fn follow_note(
        &mut self,
        path: String,
        link: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_note_position(path, link, true, w, cx);
    }

    pub(super) fn follow_note_position(
        &mut self,
        path: String,
        link: String,
        remember: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_file_edit(cx) {
            return;
        }
        let fragment = link.split('|').next().is_some_and(|s| s.contains('#'));
        if fragment && self.follow_linked_fragment(&path, &link, remember, w, cx) {
            return;
        }
        let local = fragment && self.at_note(&path);
        if !local {
            self.navigate(path.clone(), w, cx);
        }
        if !fragment {
            return;
        }
        let Some(t) = self.tabs.get(self.active).filter(|t| t.n.path == path) else {
            return;
        };
        let editor = t.e.read(cx);
        if editor.is_composing() {
            return;
        }
        let Some(row) = self.main_fragment_row(t.e.entity_id(), &editor.value(), &link, w, cx)
        else {
            return;
        };
        if local && remember {
            self.remember_jump(row, false, cx);
        }
        self.jump_in_mode(row, w, cx);
    }

    pub(super) fn travel(&mut self, back: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.travel_to(back, 0, w, cx);
    }
    fn travel_to(
        &mut self,
        back: bool,
        distance: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Outcome {
        if !self.guard_file_edit(cx) {
            return Outcome::Unchanged;
        }
        let stack = if back { &self.back } else { &self.ahead };
        let Some(target) = stack.iter().rev().nth(distance) else {
            return Outcome::Unchanged;
        };
        let path = target.path().to_owned();
        if self.tabs.iter().any(|t| t.e.read(cx).is_composing()) {
            return Outcome::Unchanged;
        }
        if let Some(t) = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == path)
            && (t.opening
                || t.conflict.is_some()
                || t.e.read(cx).is_composing()
                || self.v.changed(&path, &t.n.rev))
        {
            self.status = format!("Файл изменён или недоступен · {path}");
            return Outcome::Unchanged;
        }
        let origin = self.visit(cx);
        let mut outcome = Outcome::PathOnly;
        if let vault::Visit::Linked { linked, view } = target {
            match self.return_to_link(*linked, *view.clone(), w, cx) {
                Ok(exact) => outcome = Outcome::Position(exact),
                Err(message) => {
                    self.status = message;
                    cx.notify();
                    return Outcome::Unchanged;
                }
            }
        } else {
            self.open(path.clone(), w, cx);
            if !self.at_note(&path) {
                return Outcome::Unchanged;
            }
        }
        let (from, to) = if back {
            (&mut self.back, &mut self.ahead)
        } else {
            (&mut self.ahead, &mut self.back)
        };
        // Preserve the intermediate stops in the opposite direction. No
        // changes to either stack until the chosen note has opened.
        let Some(target) = trail::transfer(from, to, distance, origin) else {
            return Outcome::Unchanged;
        };
        if let vault::Visit::At(view) = target {
            let t = &mut self.tabs[self.active];
            if t.popout.is_some() {
                return Outcome::Position(false);
            }
            let previous_mode = t.reading;
            if !t.restore_visit(&view, &self.v, cx) {
                self.status = format!("Заметка изменилась · прежняя позиция пропущена · {path}");
                return Outcome::Position(false);
            }
            if previous_mode != t.reading {
                self.reload_page(cx);
            } else if t.reading {
                t.reading_scroll.install_folds(
                    &self.embeds.sources,
                    &self.embeds.root_revision,
                    &mut self.page,
                );
                if let Some(find) = &self.reader_find {
                    find.invalidate_layout();
                }
            }
            self.focus_document(w, cx);
            outcome = Outcome::Position(true);
        }
        outcome
    }
    pub(super) fn edit_note(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate(path.clone(), w, cx);
        if let Some(t) = self.tabs.get_mut(self.active)
            && t.n.path == path
            && t.reading
        {
            t.reading = false;
            self.reload_page(cx);
            self.focus_document(w, cx);
        }
    }
    pub(crate) fn new_note_hint(&self, origin: Option<&str>) -> String {
        let folder = match self.workspace.new_note_folder.as_str() {
            "./" => origin
                .and_then(|path| path.rsplit_once('/'))
                .map_or("/", |(folder, _)| folder),
            folder => folder,
        };
        format!(
            "{} · {folder}   ·   {}",
            self.appearance.language.text("Новая заметка", "New note"),
            self.appearance
                .language
                .text("./Имя для корня", "./Name for vault root")
        )
    }
    pub(super) fn note_origin(&self) -> Option<String> {
        self.active_file_path().or_else(|| {
            if self.empty_index().is_some() && self.selected_link(false).is_none() {
                return None;
            }
            self.visible_note().map(|t| t.n.path.clone())
        })
    }
    pub(super) fn new_note(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        let origin = self.note_origin();
        match Arc::make_mut(&mut self.v).untitled_localized(
            &self.workspace.new_note_folder,
            origin.as_deref(),
            self.appearance.language,
        ) {
            Ok(p) => {
                for (i, _) in p.match_indices('/') {
                    self.collapsed.remove(&p[..=i]);
                }
                self.refresh(cx);
                self.edit_note(p.clone(), w, cx);
                Some(p)
            }
            Err(e) => {
                self.status = e;
                None
            }
        }
    }
    pub(super) fn keep_both(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.save_conflict(false, w, cx)
    }
    pub(super) fn save_conflict(&mut self, merge: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.wait_for_recovery(cx) {
            return;
        }
        let owner = self
            .review
            .as_ref()
            .map(|r| r.id)
            .or_else(|| self.tabs.get(self.active).map(|t| t.e.entity_id()));
        if owner.is_some_and(|id| self.pending_save.as_ref().is_some_and(|p| p.contains(id))) {
            self.finish_periodic(cx);
        }
        let index = if self.review.is_some() {
            let Some(i) = self.verify_review(w, cx) else {
                return;
            };
            i
        } else {
            self.active
        };
        let Some(t) = self.tabs.get_mut(index) else {
            return;
        };
        if t.conflict.is_none() || t.opening || t.e.read(cx).is_composing() {
            return;
        }
        if !merge && self.review.is_none() && self.v.missing_copy_folder(&t.n.path) {
            let id = t.e.entity_id();
            self.review_action(conflict::Action::Show(id), w, cx);
            return;
        }
        self.begin_conflict_write(index, merge, w, cx);
    }
    pub(super) fn attach_conflict_copy(
        &mut self,
        index: usize,
        copy: Note,
        merge: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let t = &mut self.tabs[index];
        let mut mirrored = false;
        for p in self
            .split
            .iter_mut()
            .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
        {
            mirrored |= p.state.selected == t.n.path;
            p.state.retarget_copy(&t.n.path, &copy);
        }
        if let Some(tags) = &mut self.tags {
            tags.update_note(&copy);
        }
        self.status = if merge {
            format!(
                "Объединённая копия «{}». Локальная версия в черновиках.",
                copy.path
            )
        } else {
            format!(
                "Локальная версия сохранена в «{}». Исходник не изменён.",
                copy.path
            )
        };
        let original = t.n.path.clone();
        let destination = copy.path.clone();
        t.local_saves = Default::default();
        t.n = copy;
        self.wiki.pairs.remove(&t.e.entity_id());
        t.conflict = None;
        let reviewing = self.review.take().is_some();
        if mirrored && merge {
            self.sync_mirror(w, cx);
        }
        if self.active == index {
            self.history = None;
            self.park_backlinks(cx);
            self.task_trail = Default::default();
            self.wiki.popup = None;
            self.wiki.dirty = None;
        }
        self.refresh_after_copy(&original, &destination, cx);
        self.refresh_visible_graphs(cx);
        self.refresh(cx);
        if reviewing {
            self.focus_document(w, cx);
        }
    }
    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.daily_pending = false;
        if self.new_vault.is_some() {
            self.new_vault_key(e, w, cx);
            return;
        }
        if self.opening_vault.is_some() {
            cx.stop_propagation();
            w.prevent_default();
            if e.keystroke.key == "escape" {
                self.cancel_vault_open(w, cx);
            }
            return;
        }
        if self.explorer.count() != 0
            && e.keystroke.key == "escape"
            && !self.mcp_dialog_open()
            && !self.jump_busy(cx)
        {
            cx.stop_propagation();
            w.prevent_default();
            self.action(Cmd::Cancel, w, cx);
            return;
        }
        if self.history_press.suppress_repeat(e) || self.move_progress.is_some() {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if self.review.is_some() {
            if self.alternate_key(e, w, cx) {
                return;
            }
            cx.stop_propagation();
            w.prevent_default();
            if e.keystroke.key == "escape" {
                self.review_action(conflict::Action::Close, w, cx)
            } else if !e.is_held
                && let Some(redo) = crate::hotkeys::history_redo(&e.keystroke)
            {
                self.review_action(conflict::Action::ReplayChoice(redo), w, cx);
            }
            return;
        }
        if let Some(panel) = &self.pairing {
            if panel.remote_input(w, cx, e.keystroke.key == "escape") {
                return;
            }
            if let Some(input) = panel.path_input() {
                let key = &e.keystroke;
                if hotkeys::chord(key).as_deref() == Some("Ctrl+F") {
                    cx.stop_propagation();
                    w.prevent_default();
                    input.update(cx, |f, cx| f.focus(w, cx));
                    return;
                }
                if input.read(cx).focus_handle(cx).is_focused(w) {
                    if key.key != "escape" || input.read(cx).is_composing() {
                        return;
                    }
                    cx.stop_propagation();
                    w.prevent_default();
                    if !input.read(cx).value().is_empty() {
                        input.update(cx, |f, cx| f.set_value("", w, cx));
                    } else {
                        self.view_focus.focus(w, cx);
                    }
                    return;
                }
            }
            cx.stop_propagation();
            w.prevent_default();
            if e.keystroke.key == "escape" {
                self.close_pair(w, cx)
            }
            return;
        }
        if self.proposal.is_some() {
            cx.stop_propagation();
            w.prevent_default();
            if e.keystroke.key == "escape" {
                self.finish_proposal(false, w, cx);
            }
            return;
        }
        if self.clip.is_some() {
            if e.keystroke.key == "escape" {
                cx.stop_propagation();
                w.prevent_default();
                self.close_clip(w, cx);
            }
            return;
        }
        if self.publish.is_some() {
            if e.keystroke.key == "escape" {
                cx.stop_propagation();
                w.prevent_default();
                self.close_publish(w, cx);
                return;
            }
            #[cfg(unix)]
            if let Some(panel) = self.publish.as_ref()
                && !panel.busy
                && panel.visual.as_ref().is_some_and(|v| v.key(e))
            {
                cx.stop_propagation();
                w.prevent_default();
            }
            return;
        }
        if self.slides.is_some() {
            cx.stop_propagation();
            w.prevent_default();
            self.slide_key(e, w, cx);
            return;
        }
        if self.zoom.is_some() {
            cx.stop_propagation();
            w.prevent_default();
            if matches!(e.keystroke.key.as_str(), "escape" | "enter")
                || hotkeys::close_view(&e.keystroke)
            {
                self.show_picture(None, w, cx)
            } else {
                self.pictures.viewport.key(&e.keystroke.key);
                cx.notify();
            }
            return;
        }
        if self.pdf_entry_key(e, w, cx) {
            return;
        }
        if self.range_key_focused(e, w, false) {
            // Let the focused table handle the key during bubbling.
            return;
        }
        if self.card_edit_key(e, w, cx) || self.base_edit_key(e, w, cx) {
            return;
        }
        if self.manager.is_some() {
            self.manager_key(e, w, cx);
            return;
        }
        if self.picker.is_some() {
            self.picker_key(e, w, cx);
            return;
        }
        if self.ribbon_key(e, w, cx) {
            return;
        }
        if self.graph_color_key(e, w, cx) {
            return;
        }
        if self.graph_input_history_key(e, w, cx) {
            return;
        }
        if let Some(i) = self.web.active
            && self
                .web
                .items
                .get(i)
                .is_some_and(|p| p.host.is_none() && p.video.is_none())
            && !self.web_obscured()
            && !self.mcp_dialog_open()
            && self.web_find_key(i, e, self.view_focus.is_focused(w), w, cx)
        {
            return;
        }
        if self.rename.is_none()
            && self.mark_edit.is_none()
            && !self.tab_menu
            && self.graph.is_none()
            && self.review.is_none()
            && self.move_progress.is_none()
            && let Some(key) = hotkeys::chord(&e.keystroke)
            && match self.resolve_shortcut(&key) {
                Some(Cmd::FindInNote(false)) => true,
                None => key == "Ctrl+F",
                _ => false,
            }
        {
            let split = self
                .split_readers()
                .find(|(_, p)| p.selection_focus.is_focused(w))
                .map(|(target, _)| target);
            if let Some(target) = split {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    self.start_split_find(target, w, cx);
                }
                return;
            }
            // Search the focused copy without transferring the writer or its selection.
            if let Some(target) = self.focused_link_target(w, cx)
                && let Some(link) = self.pane_link(target)
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    self.find_linked_note(link, w, cx);
                }
                return;
            }
            if let Some(pane) = self
                .split
                .iter()
                .chain(self.grid.branches.iter().map(|(_, p)| p))
                .find(|p| {
                    !p.state.reading
                        && p.file.is_none()
                        && !p.state.empty_tabs.contains(&true)
                        && p.mirror.read(cx).focus_handle(cx).is_focused(w)
                })
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held && !pane.mirror.read(cx).is_composing() {
                    pane.mirror
                        .update(cx, |editor, cx| editor.open_search(false, cx));
                }
                return;
            }
        }
        if self.rename.is_none()
            && self.mark_edit.is_none()
            && !self.tab_menu
            && self.review.is_none()
            && reading::find::Host::find_key(self, e, w, cx)
        {
            return;
        }
        if self.rename.is_none()
            && self.mark_edit.is_none()
            && !self.tab_menu
            && self.preview()
            && !self.special_view()
            && self.graph.is_none()
            && self.review.is_none()
            && hotkeys::chord(&e.keystroke).as_deref() == Some("Ctrl+F")
            && self.shortcut_free("Ctrl+F")
        {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                self.start_reader_find(w, cx);
            }
            return;
        }
        if self.mark_form_key(e, w, cx) {
            return;
        }
        if self.rename.is_none()
            && !self.tab_menu
            && self.sidebar_visible()
            && (recovery_panel::List::<Snapshot>::key(self, e, w, cx)
                || recovery_panel::List::<vault::Deleted>::key(self, e, w, cx))
        {
            return;
        }
        let k = &e.keystroke;
        if k.key == "escape"
            && self.left
            && !self.bookmarks
            && !self.selection.files.is_empty()
            && self.rename.is_none()
            && !self.tab_menu
        {
            cx.stop_propagation();
            w.prevent_default();
            self.action(Cmd::ClearSelection, w, cx);
            return;
        }
        if let Some(r) = &self.rename {
            // Enter and Escape belong to the window hosting the draft.
            if r.window_title().is_some() || r.input.read(cx).is_composing() {
                return;
            }
            if r.plan.is_none() && crate::field_history::field_history_key(&r.input, e, w, cx) {
                cx.notify();
                return;
            }
            if !r.move_conflicts(cx).is_empty() && matches!(k.key.as_str(), "pageup" | "pagedown") {
                self.turn_move_conflicts(k.key == "pagedown", cx);
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
            if r.plan.is_some() && matches!(k.key.as_str(), "pageup" | "pagedown") {
                let file = crate::hotkeys::primary(k.modifiers);
                if !file || !e.is_held {
                    self.turn_rename_page(k.key.as_str() == "pagedown", file, cx);
                }
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
            let action = match k.key.as_str() {
                "escape" => Some(Cmd::Cancel),
                "enter"
                    if !e.is_held
                        && hotkeys::primary(k.modifiers)
                        && r.inline.is_none()
                        && r.plan.is_none() =>
                {
                    Some(Cmd::BrowseDestination)
                }
                "enter"
                    if !e.is_held
                        && r.plan.is_none()
                        && (r.inline.is_none()
                            || r.input.read(cx).focus_handle(cx).is_focused(w)) =>
                {
                    Some(Cmd::PlanMove)
                }
                _ => None,
            };
            if let Some(action) = action {
                cx.stop_propagation();
                w.prevent_default();
                self.action(action, w, cx)
            }
            return;
        }
        if self.move_log.is_some()
            && self.view_focus.is_focused(w)
            && matches!(k.key.as_str(), "pageup" | "pagedown")
            && !self.jump_busy(cx)
        {
            let file = crate::hotkeys::primary(k.modifiers);
            if !file || !e.is_held {
                self.turn_undo_page(k.key.as_str() == "pagedown", file, cx);
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if self.pinned_preview_key(None, k, cx) {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if matches!(
            k.key.as_str(),
            "escape"
                | "enter"
                | "up"
                | "down"
                | "left"
                | "right"
                | "pageup"
                | "pagedown"
                | "home"
                | "end"
        ) && self
            .backlinks
            .iter()
            .chain(self.sidebar.companion_links.iter().map(|(_, p)| p))
            .chain(self.linked_backlinks.iter().map(|l| &l.panel))
            .chain(self.tabs.iter().filter_map(|t| t.footer.as_ref()))
            .any(|p| p.show_filter && p.filter.read(cx).focus_handle(cx).is_focused(w))
        {
            return;
        }
        if self.outgoing_key(e, w, cx) {
            return;
        }
        if self.property_key(e, w, cx) {
            return;
        }
        if self.tag_filter_key(None, e, w, cx) || self.footnote_key(e, w, cx) {
            return;
        }
        if let Some(q) = self.outline_input()
            && q.read(cx).focus_handle(cx).is_focused(w)
        {
            if !q.read(cx).is_composing()
                && let Some(direction) =
                    outline::outline_direction(e, q.read(cx).value().is_empty())
            {
                cx.stop_propagation();
                w.prevent_default();
                self.navigate_outline(direction, w, cx);
                return;
            }
            if !q.read(cx).is_composing() && matches!(k.key.as_str(), "enter" | "escape") {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    if k.key == "escape"
                        && let Some(t) = self.panel_note(RightTab::Outline)
                    {
                        t.outline.clear_choice();
                    }
                    if k.key == "escape" && !q.read(cx).value().is_empty() {
                        q.update(cx, |q, cx| q.set_value("", w, cx));
                    } else if k.key == "escape" && self.companion_kind() == Some(RightTab::Outline)
                    {
                        self.focus_document(w, cx)
                    } else if k.key == "escape" {
                        self.action(Cmd::Outline, w, cx)
                    } else {
                        if crate::hotkeys::primary(k.modifiers) {
                            self.outline_open(true, w, cx)
                        } else {
                            self.outline_enter(w, cx)
                        }
                    }
                }
            }
            return;
        }
        let pdf_search = self.pdf.active.is_some()
            && self
                .pdf
                .find
                .as_ref()
                .is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(w));
        let pdf_viewer = self.pdf.active.is_some() && self.view_focus.is_focused(w);
        let mut assigned = false;
        if (pdf_viewer || pdf_search)
            && let Some(chord) = hotkeys::chord(k)
        {
            let cmd = match &self.file_host {
                Some(host) => host.pdf_shortcut(&chord, cx),
                None => self.resolve_shortcut(&chord),
            };
            assigned = cmd.is_some() && !matches!(cmd, Some(Cmd::Close));
            if let Some(cmd @ (Cmd::Pdf(_) | Cmd::FindInNote(false))) = cmd {
                if self
                    .pdf
                    .find
                    .as_ref()
                    .is_some_and(|f| f.input.read(cx).is_composing())
                {
                    return;
                }
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    self.action(cmd, w, cx);
                }
                return;
            }
        }
        if pdf_search && let Some(f) = &self.pdf.find {
            if !f.input.read(cx).is_composing() {
                let action = match k.key.as_str() {
                    "escape" if self.pdf_command_enabled("hide-results") => Some("hide-results"),
                    "pageup" if self.pdf_command_enabled("results-previous") => {
                        Some("results-previous")
                    }
                    "pagedown" if self.pdf_command_enabled("results-next") => Some("results-next"),
                    "enter" if k.modifiers.shift => Some("prev-hit"),
                    "enter" => Some("next-hit"),
                    "escape" => Some("close-find"),
                    _ if hotkeys::close_view(k) => Some("escape"),
                    _ => None,
                };
                if let Some(action) = action {
                    cx.stop_propagation();
                    w.prevent_default();
                    self.pdf_key(action, w, cx);
                }
            }
            return;
        }
        if pdf_viewer
            && !assigned
            && let Some(action) = self.pdf_viewer_action(k)
        {
            cx.stop_propagation();
            w.prevent_default();
            self.pdf_key(action, w, cx);
            return;
        }
        if let Some(target) = self.focused_link_target(w, cx)
            && let Some(cmd) = hotkeys::chord(k).and_then(|key| self.resolve_shortcut(&key))
            && editor_menu::linked_action(&cmd)
        {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held
                && self.module_available(&cmd)
                && let Some(link) = self.pane_link(target)
            {
                if target == PaneTarget::Active {
                    self.action(cmd, w, cx);
                } else {
                    self.status = self
                        .linked_editor_action(link, &cmd, w, cx)
                        .unwrap_or_else(|e| e);
                    cx.notify();
                }
            }
            return;
        }
        if let Some(target) = self.focused_link_target(w, cx)
            && let Some(
                cmd @ (Cmd::Read
                | Cmd::Palette
                | Cmd::CursorLink(_)
                | Cmd::CursorTag(_)
                | Cmd::Close
                | Cmd::Rename
                | Cmd::MoveCurrent
                | Cmd::Graph(true)
                | Cmd::Menu
                | Cmd::Pin
                | Cmd::LinkedBacklinks
                | Cmd::CopyUri
                | Cmd::CopyObsidianUri
                | Cmd::CopyNoteLink
                | Cmd::CopyVaultPath
                | Cmd::CopyPath
                | Cmd::OpenExternal
                | Cmd::RevealTree
                | Cmd::Reveal
                | Cmd::GoBack
                | Cmd::GoForward),
            ) = hotkeys::chord(k).and_then(|key| self.resolve_shortcut(&key))
        {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held && self.module_available(&cmd) {
                match cmd {
                    Cmd::CursorLink(mode) => self.follow_linked_cursor(target, mode, None, w, cx),
                    Cmd::Read => self.edit_main_link(target, w, cx),
                    Cmd::Close if target == PaneTarget::Secondary => self.close_other_tab(w, cx),
                    _ => {
                        let serial = self.pane_link(target).map(|l| l.visit_id);
                        if serial.is_some()
                            && target.focus(self, w, cx)
                            && self.selected_link(false).map(|l| l.visit_id) == serial
                            && self.enabled(&cmd)
                        {
                            self.action(cmd, w, cx);
                        }
                    }
                }
            }
            return;
        }
        if self.marks_key(e, w, cx) || self.tree_key(e, w, cx) {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if self.wiki_key(e, w, cx) {
            return;
        }
        if self.wiki.popup.is_none() && self.vim_key(None, e, w, cx) {
            return;
        }
        if self.wiki.popup.is_none() && self.start_slash(e, w, cx) {
            return;
        }
        if self.view_focus.is_focused(w)
            && !self.web_obscured()
            && !self.mcp_dialog_open()
            && let Some(i) = self.web.active
            && let Some(page) = self.web.items.get_mut(i)
            && page.host.is_none()
            && page.reader_key(e, cx)
        {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if self.start_recent_key(e, w, cx) {
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if !self.mcp_dialog_open() && self.split_selection_key(e, w, cx) {
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        if self.view_focus.is_focused(w)
            && self.preview()
            && !self.special_view()
            && self.graph.is_none()
            && self
                .tabs
                .get(self.active)
                .is_some_and(|t| t.reading && t.popout.is_none() && self.embeds.media_ready(t, cx))
            && let Some(command) = self.reader_selection.shortcut(e, &self.embeds.sources)
        {
            if !e.is_held || command.repeats() {
                self.reading_selection_command(command, cx);
            }
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        if self.graph_navigation_key(e, w, cx) || self.main_search_key(e, w, cx) {
            return;
        }
        let focused = self.q.read(cx).focus_handle(cx).is_focused(w);
        if !focused
            && let Some(view) = &mut self.board
            && view.nudge_preview().is_none()
            && !k.modifiers.control
            && !k.modifiers.platform
            && !k.modifiers.alt
            && ((k.modifiers.shift && k.key == "1") || k.key == "!")
        {
            cx.stop_propagation();
            w.prevent_default();
            view.fit();
            cx.notify();
            return;
        }
        if k.key == "escape"
            && self
                .hover
                .as_ref()
                .is_some_and(|h| h.in_window(None) && h.result.is_some())
        {
            self.dismiss_hover(cx);
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if k.key == "escape" && self.graph.as_mut().is_some_and(|g| g.cancel_gesture()) {
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return;
        }
        let action = match k.key.as_str() {
            "escape" if self.special_view() && !focused => Some(Cmd::Close),
            "escape" if self.graph.is_some() => Some(Cmd::Close),
            "escape" if self.tab_menu => Some(Cmd::Cancel),
            "escape"
                if self.move_log.is_some()
                    || self.deleting.is_some()
                    || self.trash.is_some()
                    || self.drafts.is_some() =>
            {
                Some(Cmd::Cancel)
            }
            "enter" if focused => return,
            _ => hotkeys::chord(k).and_then(|key| match key.as_str() {
                "Ctrl+Z" if (self.preview() && !focused) || self.live_task_key(false, w, cx) => {
                    Some(Cmd::TaskHistory(false))
                }
                "Ctrl+Y" | "Ctrl+Shift+Z"
                    if (self.preview() && !focused) || self.live_task_key(true, w, cx) =>
                {
                    Some(Cmd::TaskHistory(true))
                }
                _ => self
                    .resolve_shortcut(&key)
                    .filter(|c| !matches!(c, Cmd::Pdf(_)) && self.enabled(c)),
            }),
        };
        if matches!(
            action,
            Some(
                Cmd::VisitFootnote
                    | Cmd::InsertCallout
                    | Cmd::InsertToken(_)
                    | Cmd::Callout(_)
                    | Cmd::ToggleComment
                    | Cmd::ToggleFence
                    | Cmd::InsertMath(_)
                    | Cmd::InsertToc
                    | Cmd::InsertMermaid
                    | Cmd::InsertQuery
                    | Cmd::InsertBaseBlock
                    | Cmd::CopyBlockLink(_)
                    | Cmd::CopyFragmentUri(..)
                    | Cmd::CursorLink(_)
                    | Cmd::CursorTag(_)
                    | Cmd::PasteClipboard
                    | Cmd::PastePicture
                    | Cmd::AttachFile
                    | Cmd::PasteText(_)
                    | Cmd::PasteHtml
                    | Cmd::ResizeImage(_)
                    | Cmd::ToggleEmbed
                    | Cmd::EditCaption
                    | Cmd::RemoveAlias
                    | Cmd::SelectLink
                    | Cmd::InlineJump(_)
                    | Cmd::EditLink
                    | Cmd::RemoveLink
                    | Cmd::Occurrence(_)
                    | Cmd::CursorVertical(_)
                    | Cmd::SelectionHistory(_)
                    | Cmd::CycleCursor(_)
                    | Cmd::ReorderLines(_)
                    | Cmd::ChangeCase(_)
                    | Cmd::IndentLines(_)
                    | Cmd::Tasks(_)
                    | Cmd::FindSelection
                    | Cmd::FindBody
                    | Cmd::SelectionClipboard(_)
                    | Cmd::LineClipboard(_)
                    | Cmd::PasteLines
                    | Cmd::LocalLinkHistory(_)
                    | Cmd::ListEdit(_)
                    | Cmd::Section(_)
                    | Cmd::Surround(_)
                    | Cmd::CodeLanguage
                    | Cmd::CopySection
                    | Cmd::CopySectionBody
                    | Cmd::CopyCodeBlock
                    | Cmd::SelectCodeBlock
                    | Cmd::InsertFootnote(_)
                    | Cmd::ConvertFootnote(_)
                    | Cmd::RenameHeadingAcrossNotes
                    | Cmd::RenameHeading(_)
                    | Cmd::DefineFootnote
                    | Cmd::FootnoteLabels
                    | Cmd::RenameFootnote(_)
                    | Cmd::Format(_)
                    | Cmd::Lines(_)
                    | Cmd::Table(_)
                    | Cmd::Cells(_)
            )
        ) && !self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.e.read(cx).focus_handle(cx).is_focused(w))
        {
            return;
        }
        if let Some(c) = action {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                if matches!(c, Cmd::TaskHistory(_)) {
                    self.history_press.claim(k);
                }
                self.action(c, w, cx)
            }
        }
    }
}

#[cfg(test)]
mod link_open_tests {
    use super::*;
    use vault::FileKind::*;

    #[test]
    fn split_link_gesture_and_property_destinations_agree() {
        for kind in [Note, Canvas, Base, Pdf, Video, Audio, Image] {
            let m = LinkOpen::property_modifiers(kind, Some("split")).unwrap();
            for editing in [true, false] {
                assert!(matches!(
                    LinkOpen::from_modifiers(m, editing),
                    LinkOpen::Split
                ));
            }
        }
        assert!(LinkOpen::property_modifiers(MissingNote, Some("split")).is_none());
        for kind in [Pdf, Image, Audio, Video] {
            let m = LinkOpen::property_modifiers(kind, Some("window")).unwrap();
            assert!(matches!(
                LinkOpen::from_modifiers(m, false),
                LinkOpen::Window
            ));
        }
        assert!(LinkOpen::property_modifiers(MissingNote, Some("window")).is_none());
        for kind in [Image, Audio, Video, Pdf, Canvas, Base] {
            let m = LinkOpen::property_modifiers(kind, Some("tab")).unwrap();
            assert!(matches!(
                LinkOpen::from_modifiers(m, false),
                LinkOpen::Beside
            ));
        }
        for kind in [Csv, MissingNote] {
            assert!(LinkOpen::property_modifiers(kind, Some("tab")).is_none());
        }
        let m = LinkOpen::property_modifiers(Note, Some("tab")).unwrap();
        assert!(matches!(
            LinkOpen::from_modifiers(m, false),
            LinkOpen::Beside
        ));
        assert!(matches!(
            LinkOpen::from_modifiers(m, true),
            LinkOpen::Current
        ));
        let m = Modifiers {
            platform: true,
            alt: true,
            ..Default::default()
        };
        assert_eq!(
            matches!(LinkOpen::from_modifiers(m, false), LinkOpen::Split),
            cfg!(target_os = "macos")
        );
    }
}
