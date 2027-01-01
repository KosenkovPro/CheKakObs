use super::*;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;

impl Desk {
    pub(crate) fn outgoing_filter_bar(&self, input: &Entity<InputState>) -> Div {
        use gpui_component::{
            button::{Button, ButtonVariants},
            menu::DropdownMenu,
        };
        let lang = self.appearance.language;
        let field = input.downgrade();
        let title = lang.text("Фильтр исходящих ссылок", "Filter outgoing links");
        let menu = Button::new(("outgoing-filter", input.entity_id()))
            .ghost()
            .compact()
            .w(px(28.))
            .child(self.glyph(Icon::Filter, 17.))
            .tooltip(title)
            .accessibility_label(title)
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |mut menu, _, cx| {
                let Some(input) = field.upgrade() else {
                    return menu;
                };
                let current = input.read(cx).value();
                for (value, label) in [
                    ("", lang.text("Все ссылки", "All links")),
                    ("is:wiki", lang.text("Вики-ссылки", "Wikilinks")),
                    (
                        "is:inline",
                        lang.text("Markdown с адресом", "Inline Markdown links"),
                    ),
                    (
                        "is:reference",
                        lang.text("Ссылки по определению", "Reference links"),
                    ),
                    ("is:embed", lang.text("Встраивания", "Embeds")),
                    ("is:link", lang.text("Обычные ссылки", "Regular links")),
                    ("is:fragment", lang.text("С фрагментом", "With a fragment")),
                    ("is:repeated", lang.text("Повторяющиеся", "Repeated links")),
                    (
                        "is:block",
                        lang.text("С идентификатором блока", "With a block ID"),
                    ),
                    ("is:self", lang.text("Внутри заметки", "Within this note")),
                    ("is:web", lang.text("Веб-ссылки", "Web links")),
                    (
                        "is:uri",
                        lang.text("URI Obsidian и CheKakObs", "Obsidian and CheKakObs URIs"),
                    ),
                    (
                        "context:",
                        lang.text("Искать рядом со ссылкой…", "Search surrounding text…"),
                    ),
                    ("target:", lang.text("Искать по адресу…", "Search targets…")),
                    ("label:", lang.text("Искать по подписи…", "Search labels…")),
                ] {
                    let field = field.clone();
                    let before = current.clone();
                    let (checked, next) = vault::OutgoingFilter::menu_item(&current, value);
                    menu = menu.item(PopupMenuItem::new(label).checked(checked).on_click(
                        move |_, w, cx| {
                            let _ = field.update(cx, |q, cx| {
                                if q.is_composing() || q.value() != before {
                                    return;
                                }
                                q.replace_all(next.clone(), w, cx);
                                q.focus(w, cx);
                            });
                        },
                    ));
                }
                menu
            });
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(div().min_w_0().flex_1().child(Input::new(input)))
            .child(menu)
    }

    pub(crate) fn link_details(&mut self, i: usize, offset: Option<usize>, cx: &App) {
        if self.sidebar.links.folded
            || !self.valid_outgoing(cx)
            || !self
                .sidebar
                .links
                .filtered
                .iter()
                .skip(self.sidebar.page)
                .take(PAGE)
                .any(|&n| n == i)
        {
            return;
        }
        self.install_link_details(i, offset);
    }

    fn install_link_details(&mut self, i: usize, offset: Option<usize>) {
        self.sidebar.links.stamp = Arc::new(());
        self.sidebar.details = None;
        self.sidebar.links.cursor.select(None);
        let Some(offset) = offset else { return };
        let Some((_, rows)) = &self.sidebar.cache else {
            return;
        };
        let Some(row) = rows.get(i) else { return };
        if offset >= row.count {
            return;
        }
        self.sidebar.details = Some((i, offset));
    }

    pub(super) fn outgoing_view(&self, cx: &Context<Self>) -> (Div, Div, ScrollHandle) {
        let lang = self.appearance.language;
        let links = &self.sidebar.links;
        let mut header = div().flex().flex_col().px_2().gap_1();
        let mut right = div().flex().flex_col().gap_1();
        if let Some(q) = &links.input {
            header = header.child(self.outgoing_filter_bar(q));
        }
        if !self.valid_outgoing(cx) {
            return (
                header,
                right.child(lang.text("Обновление…", "Updating…")),
                links.scroll.clone(),
            );
        }
        let stamp = links.stamp.clone();
        let folded = links.folded;
        header = header.child(
            self.outgoing_heading(links.filtered.len(), folded)
                .on_click(cx.listener(move |d, _, _, cx| {
                    cx.stop_propagation();
                    if Arc::ptr_eq(&stamp, &d.sidebar.links.stamp) && d.outgoing_ready(cx) {
                        d.fold_outgoing(!folded, cx);
                    }
                })),
        );
        if !folded
            && let Some((text, rows)) = &self.sidebar.cache
            && let Some(source) = self.outgoing_tab()
        {
            if links.filtered.is_empty() {
                right = right.child(if links.query.is_empty() {
                    lang.text("Нет ссылок", "No links")
                } else {
                    lang.text("Нет совпадений", "No matches")
                });
            }
            let start = self.sidebar.page;
            let filter = vault::OutgoingFilter::new(&links.query);
            if start > 0 {
                right = right.child(self.outgoing_btn(
                    9999,
                    lang.text("← Назад", "← Previous").into(),
                    Cmd::LinkPage(start - PAGE),
                    cx,
                ));
            }
            for (i, &group) in links.filtered.iter().skip(start).take(PAGE).enumerate() {
                let row = &rows[group];
                let label = if row.count > 1 {
                    format!("{} · {}", row.label, row.count)
                } else {
                    row.label.clone()
                };
                let expanded = self
                    .sidebar
                    .details
                    .as_ref()
                    .filter(|(index, ..)| *index == group);
                right = right.child(
                    links.cursor.row(
                        div()
                            .flex()
                            .items_center()
                            .child(self.outgoing_btn(
                                161000 + i,
                                if expanded.is_some() { "▾" } else { "▸" }.into(),
                                Cmd::LinkDetails(
                                    group,
                                    expanded.is_none().then(|| {
                                        let hit = filter.context_hit(row, text).unwrap_or_default();
                                        hit - hit % link_cursor::EXCERPTS
                                    }),
                                ),
                                cx,
                            ))
                            .child(
                                div().flex_1().min_w_0().child(
                                    self.outgoing_btn(
                                        10000 + i,
                                        label,
                                        Cmd::Link(source.n.path.clone(), row.target.clone()),
                                        cx,
                                    )
                                    .map(|btn| self.main_link_menu(btn, group, None, row, cx)),
                                ),
                            ),
                        (group, None),
                        &links.scroll,
                        self,
                    ),
                );
                if let Some((_, offset)) = expanded {
                    const LIMIT: usize = link_cursor::EXCERPTS;
                    let offset = *offset;
                    let end = (offset + LIMIT).min(row.count);
                    right = right.child(self.outgoing_details_header(&source.n.path, row, offset));
                    if offset > 0 {
                        right = right.child(self.outgoing_btn(
                            161110,
                            lang.text("↑ Ранее", "↑ Earlier").into(),
                            Cmd::LinkDetails(group, Some(offset.saturating_sub(LIMIT))),
                            cx,
                        ));
                    }
                    for j in offset..end {
                        if let Some(hit) = row.location(text, j) {
                            let snippet = format!(
                                "{} · {}{}{}",
                                hit.row + 1,
                                hit.before.trim_start(),
                                hit.matched.replace('\n', " "),
                                hit.after.trim_end()
                            );
                            right = right.child(
                                links.cursor.row(
                                    div().text_xs().pl_2().child(
                                        self.outgoing_btn(
                                            161120 + j - offset,
                                            snippet,
                                            Cmd::LinkSource(source.n.path.clone(), Arc::new(hit)),
                                            cx,
                                        )
                                        .map(|btn| {
                                            self.main_link_menu(btn, group, Some(j), row, cx)
                                        }),
                                    ),
                                    (group, Some(j)),
                                    &links.scroll,
                                    self,
                                ),
                            );
                        }
                    }
                    if end < row.count {
                        right = right.child(self.outgoing_btn(
                            161111,
                            lang.text("↓ Ещё", "↓ More").into(),
                            Cmd::LinkDetails(group, Some(end)),
                            cx,
                        ));
                    }
                }
            }
            if links.filtered.len() > start + PAGE {
                right = right.child(self.outgoing_btn(
                    10100,
                    lang.text("Далее →", "Next →").into(),
                    Cmd::LinkPage(start + PAGE),
                    cx,
                ));
            }
        }

        right = right.child(self.suggestions_view(&links.scroll, cx));
        (header, right, links.scroll.clone())
    }
}

#[derive(Default)]
pub(super) struct Panel {
    pub(crate) input: Option<Entity<InputState>>,
    source: Option<Source>,
    enter: Option<sidebar::Enter<Modifiers>>,
    pending: Option<Task<()>>,
    stamp: Arc<()>,
    saved: bool,
    query: String,
    filtered: Vec<usize>,
    pub(super) folded: bool,
    cursor: link_cursor::Cursor,
    scroll: ScrollHandle,
}

struct Source {
    owner: EntityId,
    editor: EntityId,
    path: String,
    revision: String,
    window: Option<AnyWindowHandle>,
    text: Rope,
    token: Arc<()>,
    _watch: Subscription,
}
impl Source {
    fn matches(&self, t: &Tab, editor: &Entity<EditorState>, cx: &App) -> bool {
        self.revision == t.n.rev && self.same_buffer(t, editor, cx)
    }
    fn same_buffer(&self, t: &Tab, editor: &Entity<EditorState>, cx: &App) -> bool {
        self.owner == t.e.entity_id()
            && self.editor == editor.entity_id()
            && self.path == t.n.path
            && self.window == t.popout
            && ropes_are_instances(&self.text, editor.read(cx).committed_text())
    }
}
pub(crate) struct Guard {
    stamp: Arc<()>,
    suggestions: Option<Arc<()>>,
}

impl State {
    fn reset_outgoing(&mut self) {
        self.page = 0;
        self.details = None;
        self.links.stamp = Arc::new(());
        self.links.scroll = ScrollHandle::new();
        self.links.cursor.select(None);
    }
    fn filter_outgoing(&mut self, query: String) {
        self.reset_outgoing();
        self.links.query = query;
        self.links.filtered.clear();
        let Some((text, rows)) = &self.cache else {
            return;
        };
        let filter = vault::OutgoingFilter::new(&self.links.query);
        self.links.filtered.extend(
            rows.iter()
                .enumerate()
                .filter_map(|(i, row)| filter.matches_in(row, text).then_some(i)),
        );
    }
}

impl Desk {
    pub(crate) fn outgoing_source(&self) -> Option<(&Tab, Entity<EditorState>)> {
        if !self.workspace.outgoing
            || !self.sidebar_visible()
            || !self.inspector_shows(RightTab::Outgoing)
        {
            return None;
        }
        let t = self.outgoing_tab().filter(|t| !t.opening)?;
        let editor = if let Some(link) = self
            .selected_link(false)
            .filter(|l| l.source == t.e.entity_id())
        {
            link.editor()?
        } else {
            t.e.clone()
        };
        Some((t, editor))
    }
    fn valid_outgoing(&self, cx: &App) -> bool {
        self.sidebar.cache.is_some()
            && self.sidebar.links.pending.is_none()
            && self.outgoing_source().is_some_and(|(t, e)| {
                self.sidebar
                    .links
                    .source
                    .as_ref()
                    .is_some_and(|s| s.matches(t, &e, cx))
            })
    }
    pub(crate) fn outgoing_writable(&self, cx: &App) -> bool {
        self.sidebar.links.saved && self.outgoing_editable(cx)
    }
    pub(crate) fn outgoing_draft_editable(&self, cx: &App) -> bool {
        !self.sidebar.links.saved
            && self.outgoing_editable(cx)
            && self
                .outgoing_source()
                .is_some_and(|(t, e)| t.e == e && !t.reading && !t.picture_paste.pending())
    }
    fn outgoing_editable(&self, cx: &App) -> bool {
        self.valid_outgoing(cx)
            && !self.special_view()
            && self.outgoing_source().is_some_and(|(t, e)| {
                t.popout.is_none()
                    && t.conflict.is_none()
                    && self
                        .tabs
                        .get(self.active)
                        .is_some_and(|active| active.e == e)
                    && e.read(cx).is_editable()
                    && !e.read(cx).is_composing()
            })
    }
    pub(super) fn snapshot_outgoing(&self) -> Option<vault::OutgoingPosition> {
        let panel = &self.sidebar.links;
        if panel.source.is_none() || panel.pending.is_some() {
            return self.sidebar.saved.outgoing_position.clone();
        }
        let source = panel.source.as_ref()?;
        let tab = self.link_source(source.owner)?;
        let (text, _) = self.sidebar.cache.as_ref()?;
        if tab.n.path != source.path || tab.n.text != *text {
            return None;
        }
        link_cursor::snapshot(
            &source.path,
            &tab.n.rev,
            &panel.query,
            self.sidebar.page,
            PAGE,
            self.sidebar.details,
            &panel.cursor,
            &panel.scroll,
        )
    }

    fn install_outgoing(
        &mut self,
        text: String,
        rows: Vec<vault::Outgoing>,
        cx: &mut Context<Self>,
    ) {
        let Some((t, editor)) = self.outgoing_source() else {
            return;
        };
        if !self
            .sidebar
            .links
            .source
            .as_ref()
            .is_some_and(|s| s.matches(t, &editor, cx))
        {
            return;
        }
        self.sidebar.links.saved = t.n.text == text;
        self.sidebar.cache = Some((text, rows));
        self.sidebar
            .filter_outgoing(self.sidebar.links.query.clone());
        let Some(saved) = self.sidebar.saved.outgoing_position.take() else {
            return;
        };
        let panel = &self.sidebar.links;
        if panel.saved
            && let Some(source) = &panel.source
            && let Some((_, rows)) = &self.sidebar.cache
            && let Some(step) = link_cursor::restore(
                &saved,
                &source.path,
                &source.revision,
                &panel.query,
                rows,
                panel.filtered.iter().copied(),
                true,
            )
        {
            self.sidebar.page = step.start;
            if let Some((i, offset)) = step.expanded {
                self.install_link_details(i, Some(offset));
            }
            let panel = &mut self.sidebar.links;
            panel.cursor.resume(&saved, panel.folded, &panel.scroll);
        }
    }
    pub(super) fn restore_main_suggestions(&mut self, cx: &mut Context<Self>) {
        if self.sidebar.saved.suggestion_position.is_none()
            || self.sidebar.suggestions.is_some()
            || !self.sidebar.links.saved
            || !self.valid_outgoing(cx)
        {
            return;
        }
        let Some((t, editor)) = self.outgoing_source() else {
            return;
        };
        if t.e.read(cx).is_composing() || editor.read(cx).is_composing() {
            return;
        }
        // Opening a diagnostic target temporarily changes the rail source.
        // Consume the position only when its own note starts a fresh scan.
        let saved = self.sidebar.saved.suggestion_position.as_ref().unwrap();
        if let Some(panel) = self.restore_suggestions(t, None, saved, cx) {
            self.sidebar.saved.suggestion_position = None;
            self.sidebar.suggestions = Some(panel);
        }
    }

    pub(super) fn sync_outgoing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((t, editor)) = self.outgoing_source() else {
            if self.sidebar.links.source.is_some() {
                self.sidebar.saved.outgoing_position = self.snapshot_outgoing();
                self.sidebar.links.source = None;
                self.sidebar.links.pending = None;
                self.sidebar.links.enter = None;
                self.sidebar.cache = None;
                self.sidebar.suggestions = None;
                self.sidebar.links.filtered.clear();
                self.sidebar.reset_outgoing();
            }
            return;
        };
        let panel = &self.sidebar.links;
        if let Some(s) = panel
            .source
            .as_ref()
            .filter(|s| s.same_buffer(t, &editor, cx))
            && (self.sidebar.cache.is_some() || panel.pending.is_some())
        {
            // Autosaving this exact buffer changes the file revision, but
            // leaves all ranges, the current result page and its scroll intact.
            if s.revision != t.n.rev {
                let saved = self
                    .sidebar
                    .cache
                    .as_ref()
                    .is_some_and(|(text, _)| text == &t.n.text);
                let revision = t.n.rev.clone();
                let links = &mut self.sidebar.links;
                if let Some(source) = &mut links.source {
                    source.revision = revision;
                }
                links.stamp = Arc::new(());
                links.saved = saved;
                self.sidebar.suggestions = None;
            }
            return;
        }
        let source = Source {
            owner: t.e.entity_id(),
            editor: editor.entity_id(),
            window: t.popout,
            path: t.n.path.clone(),
            revision: t.n.rev.clone(),
            text: editor.read(cx).committed_text().clone(),
            token: Arc::new(()),
            _watch: cx.observe(&editor, |_, _, cx| cx.notify()),
        };
        let keep = t.e == editor
            && self
                .sidebar
                .suggestions
                .as_ref()
                .is_some_and(|p| p.valid_buffer(self, t, cx));
        self.sidebar.cache = None;
        if !keep {
            self.sidebar.suggestions = None;
        }
        self.sidebar.reset_outgoing();
        let panel = &mut self.sidebar.links;
        panel.saved = false;
        panel.filtered.clear();
        panel.pending = None;
        panel.enter = None;
        if panel.input.is_none() {
            let query = self.sidebar.saved.outgoing.clone();
            panel.query = query.trim().to_lowercase();
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(
                        self.appearance
                            .language
                            .text("Найти ссылку или подпись", "Find a link or label"),
                    )
                    .default_value(query)
            });
            cx.subscribe(
                &input,
                |d, q, ev: &gpui_component::input::InputEvent, cx| {
                    if matches!(ev, gpui_component::input::InputEvent::Change)
                        && d.sidebar.links.input.as_ref() == Some(&q)
                    {
                        if let Some(panel) = d.sidebar.suggestions.as_mut() {
                            panel.filter_edited();
                        }
                        d.sidebar
                            .filter_outgoing(q.read(cx).value().trim().to_lowercase());
                        cx.notify();
                    }
                },
            )
            .detach();
            panel.input = Some(input);
        }
        let text = source.text.clone();
        let token = Arc::downgrade(&source.token);
        panel.source = Some(source);
        if text.len() <= 16 * 1024 {
            let text = text.to_string();
            let rows = vault::outgoing(&text);
            self.install_outgoing(text, rows, cx);
            return;
        }
        panel.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(90))
                .await;
            if token.strong_count() == 0 {
                return;
            }
            let (text, rows) = cx
                .background_executor()
                .spawn(async move {
                    let text = text.to_string();
                    let rows = vault::outgoing(&text);
                    (text, rows)
                })
                .await;
            let _ = this.update(cx, |d, cx| {
                if !d
                    .sidebar
                    .links
                    .source
                    .as_ref()
                    .is_some_and(|s| token.ptr_eq(&Arc::downgrade(&s.token)))
                {
                    return;
                }
                if let Some(task) = d.sidebar.links.pending.take() {
                    task.detach();
                }
                d.install_outgoing(text, rows, cx);
                if let Some(enter) = d.sidebar.links.enter.take() {
                    enter.dispatch(cx, move |d, input, action, w, cx| {
                        let valid = {
                            let panel = &d.sidebar.links;
                            panel.input.as_ref() == Some(input)
                                && panel
                                    .source
                                    .as_ref()
                                    .is_some_and(|s| token.ptr_eq(&Arc::downgrade(&s.token)))
                        };
                        if valid {
                            d.first_outgoing(input, action, w, cx);
                        }
                    });
                }
                cx.notify();
            });
        }));
    }
    pub(crate) fn fold_outgoing(&mut self, folded: bool, cx: &mut Context<Self>) {
        let links = &mut self.sidebar.links;
        if links.folded != folded {
            links.folded = folded;
            links.enter = None;
            links.stamp = Arc::new(());
            links.cursor.fold(folded, &links.scroll);
            cx.notify();
        }
    }

    pub(crate) fn outgoing_page(&mut self, page: usize, cx: &App) {
        if !self.sidebar.links.folded
            && self.valid_outgoing(cx)
            && page.is_multiple_of(PAGE)
            && page < self.sidebar.links.filtered.len()
        {
            self.sidebar.reset_outgoing();
            self.sidebar.page = page;
        }
    }
    pub(crate) fn outgoing_btn(
        &self,
        id: usize,
        label: String,
        cmd: Cmd,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let guard = Guard {
            stamp: self.sidebar.links.stamp.clone(),
            suggestions: self.sidebar.suggestions.as_ref().map(|p| p.stamp()),
        };
        self.button(id, label, cmd, None, Some(guard), cx)
    }
    fn main_link_menu(
        &self,
        button: Stateful<Div>,
        group: usize,
        at: Option<usize>,
        row: &vault::Outgoing,
        cx: &Context<Self>,
    ) -> AnyElement {
        let desk = cx.weak_entity();
        let guard = Guard {
            stamp: self.sidebar.links.stamp.clone(),
            suggestions: self.sidebar.suggestions.as_ref().map(|p| p.stamp()),
        };
        let page = self.sidebar.page;
        let Some(source) = self.outgoing_tab() else {
            return button.into_any_element();
        };
        let origin = (desk.clone(), source.n.path.clone());
        link_menu::menu(
            button,
            self.appearance.language,
            row,
            origin,
            at.is_some(),
            move |action, w, cx| {
                let _ = desk.update(cx, |d, cx| {
                    use link_menu::Action;
                    let links = &d.sidebar.links;
                    if !d.outgoing_ready(cx)
                        || d.mcp_dialog_open()
                        || cx.has_active_drag()
                        || !Arc::ptr_eq(&guard.stamp, &links.stamp)
                        || links.folded
                        || page != d.sidebar.page
                        || !links
                            .filtered
                            .iter()
                            .skip(page)
                            .take(PAGE)
                            .any(|&i| i == group)
                        || at.is_some_and(|j| {
                            !d.sidebar.details.as_ref().is_some_and(|(i, first)| {
                                *i == group && (*first..*first + link_cursor::EXCERPTS).contains(&j)
                            })
                        })
                    {
                        return;
                    }
                    let Some((t, editor)) = d.outgoing_source() else {
                        return;
                    };
                    if editor.read(cx).is_composing() {
                        return;
                    }
                    let Some((text, rows)) = &d.sidebar.cache else {
                        return;
                    };
                    let Some(link) = rows.get(group) else { return };
                    match action {
                        Action::Web(opening) => {
                            let url = link.target.clone();
                            d.launch_viewer_link(&url, true, opening, w, cx);
                        }
                        Action::Follow(mode) => {
                            d.action(mode.command(t.n.path.clone(), link.target.clone()), w, cx)
                        }
                        Action::Source(opening) => {
                            let Some(hit) = at.and_then(|j| link.location(text, j)) else {
                                return;
                            };
                            if let Err(message) =
                                d.show_outgoing_hit(t.n.path.clone(), Arc::new(hit), opening, w, cx)
                            {
                                d.status = message;
                                cx.notify();
                            }
                        }
                        Action::Copy(part) => {
                            if link_menu::copy(link, text, at, part, cx).is_some() {
                                d.search_panel.match_copy = None;
                            }
                        }
                    }
                });
            },
        )
    }

    fn outgoing_ready(&self, cx: &App) -> bool {
        self.valid_outgoing(cx)
            && !self.jump_busy(cx)
            && self.picker.is_none()
            && self.rename.is_none()
            && self.deleting.is_none()
            && self.sidebar.links.input.as_ref().is_some_and(|q| {
                !q.read(cx).is_composing()
                    && q.read(cx).value().trim().to_lowercase() == self.sidebar.links.query
            })
    }
    pub(crate) fn outgoing_click(
        &mut self,
        guard: &Guard,
        cmd: Cmd,
        m: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opening = crate::sidebar::link_menu::source_open(m);
        let cmd = match cmd {
            Cmd::Link(from, target) => Cmd::clicked_link(from, target, m, false),
            other => other,
        };
        self.outgoing_invoke(guard, cmd, opening, w, cx);
    }

    pub(crate) fn main_suggestion_current(&self, stamp: &Arc<()>, cx: &App) -> bool {
        self.outgoing_ready(cx)
            && self
                .sidebar
                .suggestions
                .as_ref()
                .is_some_and(|p| !p.folded() && Arc::ptr_eq(stamp, &p.stamp()) && p.current(self))
    }

    pub(crate) fn suggestion_btn(
        &self,
        id: usize,
        label: String,
        cmd: Cmd,
        cx: &Context<Self>,
    ) -> AnyElement {
        let button = self.outgoing_btn(id, label, cmd.clone(), cx);
        let button = self.suggestion_link_control(button, &cmd, self.sidebar.suggestions.as_ref());
        if !matches!(&cmd, Cmd::Open(_) | Cmd::LinkSource(..)) {
            return button.into_any_element();
        }
        let desk = cx.weak_entity();
        let guard = Guard {
            stamp: self.sidebar.links.stamp.clone(),
            suggestions: self.sidebar.suggestions.as_ref().map(|p| p.stamp()),
        };
        let button = self.suggestion_preview_button(
            button,
            &cmd,
            self.sidebar.suggestions.as_ref(),
            None,
            cx,
        );
        let group = Arc::downgrade(&self.main_links[0].group);
        crate::sidebar::link_menu::suggestion_menu(
            button,
            self.appearance.language,
            matches!(&cmd, Cmd::LinkSource(..)),
            move |opening, w, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if group.ptr_eq(&Arc::downgrade(&d.main_links[0].group))
                        && !d.mcp_dialog_open()
                        && !cx.has_active_drag()
                    {
                        d.outgoing_invoke(&guard, cmd.clone(), opening, w, cx);
                    }
                });
            },
        )
    }

    fn outgoing_invoke(
        &mut self,
        guard: &Guard,
        cmd: Cmd,
        opening: crate::search_panel::SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.outgoing_ready(cx) || !Arc::ptr_eq(&guard.stamp, &self.sidebar.links.stamp) {
            return;
        }
        match (&guard.suggestions, &self.sidebar.suggestions) {
            (None, None) => {}
            (Some(stamp), Some(p)) if Arc::ptr_eq(stamp, &p.stamp()) && p.current(self) => {}
            _ => return,
        }
        let result = match cmd {
            Cmd::LinkSource(path, hit) => self.show_outgoing_hit(path, hit, opening, w, cx),
            Cmd::Open(path) if guard.suggestions.is_some() => {
                self.open_suggested_note(path, opening, w, cx)
            }
            cmd => return self.action(cmd, w, cx),
        };
        if let Err(message) = result {
            self.status = message;
            cx.notify();
        }
    }

    pub(crate) fn open_suggested_note(
        &mut self,
        path: String,
        opening: crate::search_panel::SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        use crate::search_panel::SearchOpen;
        if !self.v.contains_note(&path)
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
        {
            return Err(self
                .appearance
                .language
                .text(
                    "Цель недоступна · обновите упоминания",
                    "Target unavailable. Refresh mentions",
                )
                .into());
        }
        match opening {
            SearchOpen::Current => {
                self.action(Cmd::Open(path), w, cx);
                Ok(())
            }
            SearchOpen::Duplicate => self.new_note_tab(path, w, cx),
            SearchOpen::Place(place) => self.place_search_result(&path, place, None, w, cx),
        }
    }

    pub(crate) fn show_outgoing_hit(
        &mut self,
        path: String,
        hit: Arc<vault::SearchHit>,
        opening: crate::search_panel::SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        use crate::search_panel::SearchOpen;
        let stale = "Источник изменился. Выберите вхождение заново";
        let (t, editor) = self.outgoing_source().ok_or(stale)?;
        if path != t.n.path || editor.read(cx).is_composing() {
            return Err(stale.into());
        }
        let owner = t.e.entity_id();
        let range = hit.selection_in(&editor.read(cx).value()).ok_or(stale)?;
        let text = editor.read(cx).committed_text().clone();
        match opening {
            SearchOpen::Current => self.action(Cmd::LinkSource(path, hit), w, cx),
            SearchOpen::Duplicate => self.duplicate_range(owner, text, range, w, cx),
            SearchOpen::Place(place) => {
                return self.place_source_range(owner, text, range, place, w, cx);
            }
        }
        Ok(())
    }

    fn first_outgoing(
        &mut self,
        _: &Entity<InputState>,
        modifiers: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.outgoing_ready(cx) || self.sidebar.links.folded {
            return;
        }

        let links = &self.sidebar.links;
        let choice = links
            .cursor
            .selected
            .or_else(|| links.filtered.get(self.sidebar.page).map(|&id| (id, None)));
        if let Some((group, occurrence)) = choice
            && let Some((text, rows)) = &self.sidebar.cache
            && let Some(row) = rows.get(group)
            && let Some(t) = self.outgoing_tab()
        {
            if let Some(j) = occurrence {
                let Some(hit) = row.location(text, j) else {
                    return;
                };
                let guard = Guard {
                    stamp: links.stamp.clone(),
                    suggestions: self.sidebar.suggestions.as_ref().map(|p| p.stamp()),
                };
                return self.outgoing_click(
                    &guard,
                    Cmd::LinkSource(t.n.path.clone(), Arc::new(hit)),
                    modifiers,
                    w,
                    cx,
                );
            }
            let cmd = Cmd::clicked_link(t.n.path.clone(), row.target.clone(), modifiers, false);
            self.action(cmd, w, cx);
        }
    }
    fn apply_link_step(&mut self, step: link_cursor::Step, cx: &mut Context<Self>) {
        if self.sidebar.page != step.start {
            self.outgoing_page(step.start, cx);
        }
        if self.sidebar.details != step.expanded {
            if let Some((i, offset)) = step.expanded {
                self.link_details(i, Some(offset), cx);
            } else if let Some((i, ..)) = self.sidebar.details {
                self.link_details(i, None, cx);
            }
        }
        self.sidebar.links.cursor.select(step.selected);
        cx.notify();
    }

    pub(crate) fn outgoing_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(input) = self
            .sidebar
            .links
            .input
            .clone()
            .filter(|q| q.read(cx).focus_handle(cx).is_focused(w))
        else {
            return false;
        };
        if self.outgoing_source().is_none() {
            return false;
        }
        if input.read(cx).is_composing() {
            return true;
        }
        let empty = input.read(cx).value().is_empty();
        if let Some(p) = self.sidebar.suggestions.as_ref()
            && let Some(cmd) = p.key_command(e)
        {
            w.prevent_default();
            cx.stop_propagation();
            if !cx.has_active_drag() {
                let guard = Guard {
                    stamp: self.sidebar.links.stamp.clone(),
                    suggestions: Some(p.stamp()),
                };
                self.sidebar.links.enter = None;
                self.outgoing_click(&guard, cmd, e.keystroke.modifiers, w, cx);
            }
            return true;
        }
        if self
            .sidebar
            .suggestions
            .as_ref()
            .is_some_and(|p| p.reserves_key(e))
        {
            w.prevent_default();
            cx.stop_propagation();
            return true;
        }
        if let Some(fold) = link_cursor::fold_key(e, empty, self.sidebar.links.folded) {
            w.prevent_default();
            cx.stop_propagation();
            if !e.is_held && self.outgoing_ready(cx) && !cx.has_active_drag() {
                self.fold_outgoing(fold, cx);
            }
            return true;
        }
        if let Some(direction) = link_cursor::direction(e, empty) {
            w.prevent_default();
            cx.stop_propagation();
            let links = &self.sidebar.links;
            if self.outgoing_ready(cx)
                && !cx.has_active_drag()
                && let Some((text, rows)) = &self.sidebar.cache
                && let Some(step) = links.cursor.step(
                    rows,
                    text,
                    &links.query,
                    &links.filtered,
                    self.sidebar.page,
                    PAGE,
                    self.sidebar.details,
                    &links.scroll,
                    direction,
                )
            {
                self.apply_link_step(step, cx);
            }
            return true;
        }
        match e.keystroke.key.as_str() {
            "escape" if !e.is_held => {
                self.sidebar.links.cursor.select(None);
                if input.read(cx).value().is_empty() {
                    self.focus_document(w, cx);
                } else {
                    input.update(cx, |q, cx| q.set_value("", w, cx));
                    self.sidebar.filter_outgoing(String::new());
                    cx.notify();
                }
            }
            "enter" if !e.is_held => {
                self.sync_outgoing(w, cx);
                let action = e.keystroke.modifiers;
                let queued = {
                    let panel = &mut self.sidebar.links;
                    if panel.pending.is_some() {
                        panel.enter = Some(sidebar::Enter::new(&input, action, w, cx));
                        true
                    } else {
                        false
                    }
                };
                if !queued {
                    self.first_outgoing(&input, action, w, cx);
                }
            }
            "enter" | "escape" => {}
            _ => return true,
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }
}

impl Desk {
    pub(crate) fn main_outgoing_mcp(
        &mut self,
        session: &mut crate::mcp_session::references::Session,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use crate::mcp_session::references::{self as refs, Data, Effect, WAIT};
        if self.mcp_dialog_open() || !self.outgoing_ready(cx) || cx.has_active_drag() {
            return Err(WAIT);
        }
        let (t, editor) = self.outgoing_source().ok_or(WAIT)?;
        if editor.read(cx).is_composing() {
            return Err(WAIT);
        }
        let links = &self.sidebar.links;
        if matches!(name, "desktop_suggestions" | "desktop_suggestion_control") {
            let state = crate::suggestions::mcp::State {
                window: None,
                draft: !links.saved,
                draft_editable: self.outgoing_draft_editable(cx),
                tab: t,
                source: &links.stamp,
                panel: self.sidebar.suggestions.as_ref(),
                writable: self.outgoing_writable(cx),
                active: self.visible_note().map(|t| t.e.entity_id()),
            };
            let request = self.suggestion_request(session, state, name, a)?;
            return self.run_main_suggestion(request, w, cx);
        }
        let (text, rows) = self.sidebar.cache.as_ref().ok_or(WAIT)?;
        let path = t.n.path.clone();
        let panel = refs::Panel {
            active: self.visible_note().map(|t| t.e.entity_id()),
            path: &path,
            source: &links.stamp,
            input: links.input.as_ref().ok_or(WAIT)?,
            scroll: &links.scroll,
            pinned: self.panel_path(RightTab::Outgoing).is_some(),
            start: self.sidebar.page,
            limit: PAGE,
            paged: true,
            expanded: self.sidebar.details,
            cursor: Some(&links.cursor),
            data: Data::Links(
                text,
                rows,
                &links.filtered,
                links.folded,
                crate::tree_style::Style::new(self).describe_heading(),
            ),
        };
        match session.dispatch(panel, self, name, a, w, cx)? {
            Effect::Done(reply) => {
                if name == "desktop_reference_control" && a["operation"] == "copyResult" {
                    self.search_panel.match_copy = None;
                }
                if a["operation"] == "filter" {
                    self.sidebar
                        .filter_outgoing(a["query"].as_str().unwrap_or("").trim().to_lowercase());
                }
                return Ok(reply);
            }
            Effect::Fold(folded) => self.fold_outgoing(folded, cx),
            Effect::Navigate(step) => self.apply_link_step(step, cx),
            Effect::Pin(_) => self.toggle_panel_pin(RightTab::Outgoing),
            Effect::Page(start) => self.outgoing_page(start, cx),
            Effect::Details(i, start) => self.link_details(i, start, cx),
            Effect::Web(target, opening) => return self.open_internal_web(&target, opening, w, cx),
            Effect::Link(target, opening) => self.action(opening.command(path, target), w, cx),
            Effect::Hit(hit, opening) => self
                .show_outgoing_hit(path, Arc::new(hit), opening, w, cx)
                .map_err(|_| WAIT)?,
            _ => return Err(WAIT),
        }
        cx.notify();
        Ok(refs::dispatched())
    }
}
