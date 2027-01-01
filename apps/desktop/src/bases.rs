type ChoiceGeometry = std::rc::Rc<std::cell::Cell<Option<(usize, Pixels, Pixels, Pixels)>>>;

use super::*;
mod cell;
mod csv;
mod display;
mod header;
pub(crate) use csv::CsvDownloads;
use csv::CsvScope;
mod cards;
mod remote;
pub(crate) use remote::{RemoteCovers, remote_image};
pub(crate) mod compact;
mod find;
mod folds;
mod formula_icons;
mod kanban;
pub(crate) use cell::CellPlan;
pub(crate) use kanban::CardPlan;
mod cell_links;
mod selection;
pub(crate) use selection::{DefinitionPlan, FileRequest, PastePlan, PropertySteps};
mod create;
mod embedded;
mod empty;
mod mcp;
mod refresh;
pub(super) use create::InsertTarget;
mod rename;
pub(crate) use embedded::{AnchorTransfer, Host, WindowAction};
pub(crate) use embedded::{InlineBases, WindowBlocks};
use vault::bases::{Cover, Document, Marker, Presentation};

// Keep the saved label intact. Only ambiguous captions get a visible
// one-based position, shared by the picker and tab strip.
fn repeated_views(doc: &Document) -> std::collections::BTreeSet<&str> {
    let mut seen = std::collections::BTreeSet::new();
    doc.views
        .iter()
        .map(String::as_str)
        .filter(|name| !seen.insert(*name))
        .collect()
}

fn view_label(doc: &Document, index: usize, lang: vault::UiLanguage) -> (Icon, String) {
    let (icon, label) = view_style(doc.view_kind(index), lang);
    let Some(issue) = doc.view_issue(index) else {
        return (icon, label.to_owned());
    };
    let detail = view_issue_text(issue, doc.view_kind(index), lang);
    (icon, format!("{label} · {detail}"))
}

pub(crate) fn view_issue_text(
    issue: &vault::bases::ViewIssue,
    kind: Option<&str>,
    lang: vault::UiLanguage,
) -> String {
    let detail = if lang == vault::UiLanguage::Ru {
        issue.message.clone()
    } else {
        match issue.code {
            "changedView" => "The view list changed. Select a view again".into(),
            "missingView" => "The linked view was not found. Choose another view".into(),
            "ambiguousView" => "Multiple views share this name. Choose a view by position".into(),
            "invalidType" => "Expected a text value for type".into(),
            "unsupportedType" => format!("Unsupported view type · {}", kind.unwrap_or("—")),
            "invalidName" => "Expected a text value for name".into(),
            "presentation" if issue.path.ends_with(".cardSize") => {
                "Card width must be between 60 and 1200".into()
            }
            "presentation" if issue.path.ends_with(".imageAspectRatio") => {
                "Image aspect ratio must be between 0.1 and 10".into()
            }
            "presentation" if issue.path.ends_with(".imageFit") => "Use cover or contain".into(),
            "presentation" => "Use bullet, number or none".into(),
            "groupOrder" => "Check groupBy and groupOrder for invalid or duplicate keys".into(),
            "settingsLimit" => "Limit sorting to 16 properties and separator to 128 bytes".into(),
            "summaries" => "Summaries require a table view".into(),
            "columnLimit" => "A view supports up to 64 columns".into(),
            _ => issue.message.clone(),
        }
    };
    format!("{} · {detail}", issue.path)
}

fn view_style(kind: Option<&str>, lang: vault::UiLanguage) -> (Icon, &'static str) {
    match kind {
        Some("table") => (Icon::Table, lang.text("Таблица", "Table")),
        Some("cards") => (Icon::Cards, lang.text("Карточки", "Cards")),
        Some("kanban") => (Icon::SelectColumns, lang.text("Канбан", "Kanban")),
        Some("list") => (Icon::PropertyList, lang.text("Список", "List")),
        _ => (Icon::Layout, lang.text("Другой тип", "Other view type")),
    }
}

pub(crate) fn summary_text(value: &str, lang: vault::UiLanguage) -> String {
    if lang == vault::UiLanguage::Ru {
        rename::summaries::label(value)
    } else {
        value
            .strip_suffix(" · ")
            .map_or_else(|| value.to_owned(), |name| format!("{name} · —"))
    }
}

use vault::bases::{PAGE_SIZE as PAGE, TabRequest};

pub(super) struct View {
    pub path: String,
    pub index: usize,
    pub data: Option<vault::Result<Document>>,
    source: bool,
    resize: Option<rename::width::Drag>,
    cell_load: Option<cell::Loading>,
    cell: Option<cell::Editor>,
    empty: Option<empty::Picker>,
    edit: Option<rename::Edit>,
    sort: Option<(usize, bool)>,
    offset: usize,
    found: Option<String>,
    table_font: header::TableFont,
    revealing_row: std::rc::Rc<std::cell::Cell<bool>>,
    folds: folds::Folds,
    interrupted_range: bool,
    history_focus: Option<FocusHandle>,
    paste: Option<std::rc::Rc<selection::PasteReview>>,
    item_review: Option<std::rc::Rc<vault::bases::KanbanCard>>,
    summary: Option<selection::summary::Panel>,
    selection: Option<selection::Selection>,
    link_page: Option<cell_links::Page>,
    link_keys: Option<cell_links::Keys>,
    pub scroll: ScrollHandle,
    pub choices: ScrollHandle,
    catalog_cursor: Option<usize>,
    raw_scroll: ScrollHandle,
    choice_geometry: ChoiceGeometry,
    cards: cards::Shared,
    pub images: Arc<Vec<String>>,
    generation: Arc<()>,
    tree: std::sync::Weak<Vault>,
    checking: bool,
    row_writes: Arc<vault::bases::RowWrites>,
    external: Option<String>,
    csv: csv::State,
    csv_separator: vault::bases::CsvSeparator,
    formatted_csv: std::collections::BTreeSet<usize>,
    formats: display::Formats,
    pending_tab: Option<TabRequest>,
    unresolved: Option<Arc<embedded::Unresolved>>,
    embedded_separators: std::collections::BTreeMap<usize, vault::bases::CsvSeparator>,
}
impl View {
    fn catalog_revision(&self) -> Option<&str> {
        self.data
            .as_ref()?
            .as_ref()
            .ok()
            .and_then(Document::file_revision)
            .or_else(|| self.unresolved.as_ref().map(|u| u.revision.as_str()))
    }
    fn random_sample(&self) -> Option<&str> {
        self.data
            .as_ref()?
            .as_ref()
            .ok()?
            .table
            .as_ref()
            .ok()?
            .random_sample
            .as_deref()
    }

    fn move_page(&mut self, offset: usize) {
        self.found = None;
        self.cell_load = None;
        self.offset = offset;
        self.refresh_images();
        self.restart_page_scroll();
    }
    fn restart_page_scroll(&mut self) {
        let x = self.scroll.offset().x;
        self.scroll = ScrollHandle::default();
        self.revealing_row = Default::default();
        if let Some(Ok(doc)) = &self.data
            && let Ok(table) = &doc.table
            && table.presentation == Presentation::Table
        {
            self.scroll.set_offset(point(x, px(0.)));
        }
    }
    fn set_order(&mut self, order: Option<(usize, bool)>) -> bool {
        let Some(Ok(doc)) = &mut self.data else {
            return false;
        };
        let Ok(table) = &mut doc.table else {
            return false;
        };
        if let Some((column, desc)) = order {
            if column >= table.headers.len() {
                return false;
            }
            table.sort(Some(column), desc);
        } else {
            table.restore_saved_order();
        }
        self.sort = order;
        self.move_page(0);
        true
    }
    pub(crate) fn capture(&self, state: &mut vault::BaseState) {
        if state.view != self.index {
            state.view = self.index;
            state.view_name = None;
            state.view_revision = None;
            state.position = None
        }
        if let Some(TabRequest::Named(name)) = &self.pending_tab
            && vault::bases::valid_saved_name(name)
        {
            state.view_name = Some(name.clone());
            state.view_revision = None;
            state.position = None;
        }
        if let Some(TabRequest::Numbered(revision)) = &self.pending_tab {
            state.view_name = None;
            state.view_revision = Some(revision.clone());
        }
        if let Some(Ok(doc)) = &self.data {
            state.view_name = doc.saved_view_name().map(str::to_owned);
            state.view_revision = doc
                .file_revision()
                .filter(|_| state.view_name.is_none())
                .map(str::to_owned);
            let Ok(table) = &doc.table else {
                state.position = None;
                return;
            };
            state.position = self.capture_position(doc);
            doc.capture_csv_display(state, self.csv_separator, self.csv_formatted(), |i| {
                self.column_format(table, i)
            });
        }
    }
    fn capture_position(&self, doc: &Document) -> Option<vault::bases::Position> {
        let p = self.scroll.offset();
        doc.position_with_range(
            self.sort,
            self.offset,
            [p.x, p.y].map(|v| (-f32::from(v)).round() as u16),
            self.folds.capture(doc),
            self.saved_range(doc),
        )
    }

    fn install_position(
        &mut self,
        pos: vault::bases::Position,
        doc: &Document,
    ) -> Option<vault::bases::SavedRange> {
        self.folds = folds::Folds::restore(doc, pos.folds.as_ref());
        self.sort = pos.sort;
        self.offset = usize::from(pos.page) * PAGE;
        let [x, y] = pos.scroll.map(|n| px(-f32::from(n)));
        self.scroll.set_offset(point(x, y));
        pos.selection
    }
    fn refresh_images(&mut self) {
        self.cards = Default::default();
        self.resize = None;
        self.paste = None;
        self.item_review = None;
        self.summary = None;
        self.selection = None;
        self.link_page = None;
        self.link_keys = None;
        let mut paths = Vec::new();
        if let Some(Ok(doc)) = &self.data
            && let Ok(table) = &doc.table
        {
            for (i, item) in table.rows.iter().enumerate().skip(self.offset).take(PAGE) {
                if self.folds.hidden(table, i) {
                    continue;
                }
                cards::queue_images(item, i, &self.cards.borrow(), &mut paths);
                if paths.len() == 32 {
                    break;
                }
            }
        }
        self.images = Arc::new(paths);
    }
}
impl Desk {
    pub(super) fn special_view(&self) -> bool {
        self.empty_index().is_some()
            || self.pdf.active.is_some()
            || self.web.active.is_some()
            || self.board.is_some()
            || self.base.is_some()
    }
    pub(super) fn base_states(&self) -> Vec<vault::BaseState> {
        let mut states = self.bases.clone();
        if let Some(v) = &self.base
            && let Some(state) = states.iter_mut().find(|t| t.path == v.path)
        {
            v.capture(state);
        }
        states
    }
    pub(super) fn leave_base(&mut self) {
        if let Some(view) = self.base.take() {
            for tab in &mut self.bases {
                if tab.path == view.path {
                    view.capture(tab);
                }
                tab.active = false
            }
        }
    }
    pub(super) fn close_base(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.guard_active_file(cx) {
            return;
        }
        if self.file_host.is_some() {
            w.remove_window();
            return;
        }
        if self.return_parked_file(w, cx) {
            return;
        }
        let visual = self.remember_file();
        if self.close_shared(visual, w, cx) {
            return;
        }
        self.close_linked_file(cx);
        if let Some(v) = self.base.take() {
            self.file_slots.retain(|(p, _)| p != &v.path);
            self.bases.retain(|b| b.path != v.path)
        }
        if self.after_file_close(visual, w, cx) {
            return;
        }
        if self.tabs.is_empty() {
            if let Some(tab) = self.bases.last() {
                return self.show_base(tab.path.clone(), None, w, cx);
            }
            if let Some(tab) = self.boards.last() {
                return self.show_board(tab.path.clone(), w, cx);
            }
        }
        self.status = self
            .tabs
            .get(self.active)
            .map_or_else(|| "Нет открытых заметок".into(), |t| t.n.path.clone());
        self.focus_document(w, cx);
        cx.notify()
    }
    fn choose_tab_view(
        &mut self,
        token: &std::sync::Weak<()>,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.watched_bases(false).find_map(|(view, embed)| {
            if embed.is_some() || !token.ptr_eq(&Arc::downgrade(&view.generation)) {
                return None;
            }
            Some((view.path.clone(), view.catalog_revision()?.to_owned()))
        });
        if let Some((path, revision)) = target {
            self.open_base_request(
                path,
                Some(index),
                Some(TabRequest::Numbered(revision)),
                w,
                cx,
            );
        }
    }

    pub(super) fn show_base(
        &mut self,
        path: String,
        selected: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = selected.and_then(|_| {
            let view = self.base.as_ref().filter(|v| v.path == path)?;
            let revision = view.catalog_revision()?;
            Some(TabRequest::Numbered(revision.to_owned()))
        });
        self.open_base_request(path, selected, request, w, cx)
    }
    pub(super) fn show_base_link(
        &mut self,
        path: String,
        link: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match vault::bases::view_fragment(link) {
            Ok(name) => self.open_base_selection(path, None, name, w, cx),
            Err(e) => {
                self.status = e;
                cx.notify()
            }
        }
    }
    pub(super) fn open_base_selection(
        &mut self,
        path: String,
        selected: Option<usize>,
        name: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_base_request(path, selected, name.map(TabRequest::Named), w, cx)
    }
    fn open_base_request(
        &mut self,
        path: String,
        selected: Option<usize>,
        request: Option<TabRequest>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus_file_group(&path, w, cx) {
            return;
        }
        if !self.workspace.bases {
            self.status = "Включите «Базы» в настройках встроенных модулей".into();
            cx.notify();
            return;
        }
        if !self.sync(w, cx) {
            return;
        }
        self.leave_board();
        self.leave_base();
        self.leave_graph();
        let state = if let Some(b) = self.bases.iter_mut().find(|b| b.path == path) {
            b.active = true;
            if let Some(index) = selected {
                b.view_name = None;
                b.view_revision = None;
                if index != b.view {
                    b.view = index;
                    b.position = None;
                }
            }
            b.clone()
        } else {
            let state = vault::BaseState {
                display: None,
                view_revision: None,
                view_name: None,
                path: path.clone(),
                view: selected.unwrap_or(0),
                active: true,
                position: None,
            };
            self.bases.push(state.clone());
            state
        };
        self.visit_document(&path);
        self.status = format!("{path} · Базы");
        self.view_focus.focus(w, cx);
        let request = request.or_else(|| selected.map(|_| TabRequest::Explicit));
        self.base = Some(Self::load_selection(self.v.clone(), &state, request, cx));
        cx.notify();
    }
    pub(super) fn load_base(&self, state: &vault::BaseState, cx: &mut Context<Self>) -> View {
        Self::load_base_from(self.v.clone(), state, cx)
    }
    fn load_base_from(vault: Arc<Vault>, state: &vault::BaseState, cx: &mut Context<Self>) -> View {
        Self::load_selection(vault, state, None, cx)
    }
    fn load_selection(
        vault: Arc<Vault>,
        state: &vault::BaseState,
        request: Option<TabRequest>,
        cx: &mut Context<Self>,
    ) -> View {
        let path = state.path.clone();
        let index = state.view;
        let saved = state.position.clone();
        let display = state.display.clone();
        let request = request.or_else(|| TabRequest::saved(state));
        let generation = Arc::new(());
        let token = Arc::downgrade(&generation);
        let view = View {
            path: path.clone(),
            index,
            data: None,
            source: false,
            resize: None,
            cell_load: None,
            cell: None,
            empty: None,
            edit: None,
            sort: None,
            choices: ScrollHandle::default(),
            catalog_cursor: None,
            raw_scroll: ScrollHandle::default(),
            choice_geometry: Default::default(),
            scroll: ScrollHandle::default(),
            offset: 0,
            found: None,
            table_font: Default::default(),
            revealing_row: Default::default(),
            folds: Default::default(),
            interrupted_range: false,
            history_focus: None,
            paste: None,
            item_review: None,
            summary: None,
            selection: None,
            link_page: None,
            link_keys: None,
            cards: Default::default(),
            images: Arc::default(),
            generation,
            tree: Arc::downgrade(&vault),
            checking: false,
            row_writes: Arc::default(),
            external: None,
            csv: Default::default(),
            csv_separator: Default::default(),
            formatted_csv: Default::default(),
            formats: Default::default(),
            pending_tab: request.clone(),
            unresolved: None,
            embedded_separators: Default::default(),
        };
        let retry = (state.clone(), request.clone());
        let task = cx.background_executor().spawn(async move {
            let mut selected = index;
            let cancelled = || token.strong_count() == 0;
            let mut unresolved = None;
            let preview = vault.preview_base(&path, index, request.as_ref(), cancelled);
            let mut data = embedded::unpack_preview(preview, &mut unresolved).map(|(_, i, doc)| {
                selected = i;
                doc
            });
            let restored = data.as_mut().ok().and_then(|doc| {
                let pos = if selected == index && saved.is_some() {
                    saved
                } else {
                    display
                        .as_ref()
                        .and_then(|state| doc.remembered_position(state))
                };
                doc.restore_position(pos)
            });
            let interrupted = vault.pending_base_range().unwrap_or(true);
            (
                token,
                data,
                restored,
                selected,
                interrupted,
                unresolved,
                display,
            )
        });
        cx.spawn(async move |this, cx| {
            let (token, data, restored, selected, interrupted, unresolved, display) = task.await;
            let _ = this.update(cx, |s, cx| {
                let other = s
                    .split
                    .iter_mut()
                    .chain(s.grid.branches.iter_mut().map(|(_, p)| p))
                    .filter_map(|p| match p.file.as_mut()? {
                        pane_file::Preview::Base(v) => Some(v.as_mut()),
                        _ => None,
                    });
                if let Some(v) = s
                    .base
                    .iter_mut()
                    .chain(other)
                    .find(|v| token.ptr_eq(&Arc::downgrade(&v.generation)))
                {
                    if v.row_writes.pending() {
                        // This initial load has no editable data to preserve.
                        *v = Self::load_selection(s.v.clone(), &retry.0, retry.1, cx);
                        cx.notify();
                        return;
                    }
                    v.interrupted_range = interrupted;
                    v.index = selected;
                    v.unresolved = unresolved;
                    if data.is_ok() {
                        v.pending_tab = None;
                    }
                    if let (Some(saved), Ok(doc)) = (&display, &data)
                        && let Some((separator, formatted, columns)) =
                            doc.restored_csv_display(saved)
                        && let Ok(table) = &doc.table
                    {
                        v.csv_separator = separator;
                        if formatted {
                            v.formatted_csv.insert(selected);
                        }
                        for &(column, format) in columns {
                            if let Some(key) = table.column_key(column) {
                                v.formats
                                    .entry(selected)
                                    .or_default()
                                    .insert(key.to_owned(), format);
                            }
                        }
                    }
                    let range =
                        restored.and_then(|pos| v.install_position(pos, data.as_ref().ok()?));
                    v.data = Some(data);
                    v.refresh_images();
                    if let Some(range) = range {
                        v.restore_range(range, cx);
                    }
                    cx.notify()
                }
            });
        })
        .detach();
        view
    }
    pub(super) fn base_view(&self, view: &View, cx: &Context<Self>) -> Div {
        self.width_events(self.base_panel(view, None, cx), view, None, cx)
    }
    fn base_icon(&self, button: Stateful<Div>, icon: Icon, label: &'static str) -> Stateful<Div> {
        let hover = self.chrome_hover();
        button
            .role(Role::Button)
            .aria_label(label)
            .size(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child(self.glyph(icon, 17.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
    }

    fn base_panel(&self, view: &View, at: Option<(Host, usize)>, cx: &Context<Self>) -> Div {
        let token = || Arc::downgrade(&view.generation);
        let lang = self.appearance.language;
        if let Some(item) = &view.item_review {
            return self.base_item_review(view, at, item, cx);
        }
        if let Some(search) = self.inline_search_panel(view, at, cx) {
            return search;
        }
        if let Some(panel) = &view.summary {
            return self.summary_panel(view, panel, cx);
        }
        if let Some(plan) = &view.paste {
            return self.paste_panel(plan, cx);
        }
        if let Some(panel) = self.cursor_edit_panel(view, at, cx) {
            return panel;
        }
        let mut area = div().flex().flex_col().size_full().min_w_0().p_2().gap_1();
        let path = view.path.clone();
        let tint = self.selected();
        let panel = self.panel();
        let line = if self.appearance.light {
            rgb(0xdcdbe1)
        } else {
            rgb(0x414048)
        };
        let current_kind = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|doc| doc.view_kind(view.index));
        let current_icon = view_style(current_kind, lang).0;
        let mut bar = div()
            .flex()
            .items_center()
            .flex_none()
            .gap_1()
            .min_w_0()
            .flex_wrap()
            .child(self.glyph(current_icon, 17.))
            .child(
                div()
                    .id("base-title")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .tooltip({
                        let path = path.clone();
                        move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                        }
                    })
                    .child(if let Some(load) = &view.cell_load {
                        format!(
                            "{} · {}",
                            lang.text(
                                "Чтение свойства · Esc для отмены",
                                "Loading property · Esc to cancel"
                            ),
                            load.path
                        )
                    } else {
                        view.path.clone()
                    }),
            );
        let refresh_label = if view.random_sample().is_some() {
            lang.text(
                "Обновить и пересчитать random()",
                "Refresh and recalculate random()",
            )
        } else {
            lang.text("Обновить", "Refresh")
        };
        if let Some(loc) = at {
            let id = token();
            let index = view.index;
            let selected = view
                .data
                .as_ref()
                .and_then(|d| d.as_ref().ok())
                .map(|_| index);
            if let Some(revision) = view
                .data
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .and_then(Document::file_revision)
                .map(str::to_owned)
                && self.v.is_base(&path)
            {
                let p = path.clone();
                bar = bar.child(
                    self.base_icon(
                        div().id("inline-open"),
                        Icon::Outgoing,
                        lang.text("Открыть базу", "Open base"),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        match loc.0 {
                            Host::Pane(pane) if s.focus_base_host(pane, w, cx) => s
                                .open_base_request(
                                    p.clone(),
                                    Some(index),
                                    Some(TabRequest::Numbered(revision.clone())),
                                    w,
                                    cx,
                                ),
                            Host::Window(editor) => s.open_window_target(
                                editor,
                                p.clone(),
                                WindowAction::Base(index, revision.clone()),
                                w,
                                cx,
                            ),
                            _ => {}
                        }
                    })),
                );
            }
            if self.can_try_first(loc) {
                let key = token();
                bar = bar.child(
                    div()
                        .id("inline-first")
                        .cursor_pointer()
                        .text_sm()
                        .text_color(self.accent())
                        .child(lang.text("Открыть первое представление", "Try first view"))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            if s.can_try_first(loc) {
                                s.inline_reload(loc, &key, Some(0), cx);
                            }
                        })),
                );
            }
            if self.pin_candidate(loc).is_some() {
                let key = token();
                bar = bar.child(
                    self.base_icon(
                        div().id("inline-pin-view"),
                        Icon::PinView,
                        lang.text(
                            "Заменить якорь в заметке на текущее представление",
                            "Set note link to current view",
                        ),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if let Err(message) = s.edit_embed_anchor(loc, false, &key, w, cx) {
                            s.status = message;
                            cx.notify();
                        }
                    })),
                );
            }
            if self.can_clear_anchor(loc) {
                let key = token();
                bar = bar.child(
                    self.base_icon(
                        div().id("inline-clear-anchor"),
                        Icon::ClearQuery,
                        lang.text(
                            "Удалить якорь из заметки и открывать первое представление",
                            "Remove note anchor and use the first view",
                        ),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if let Err(message) = s.edit_embed_anchor(loc, true, &key, w, cx) {
                            s.status = message;
                            cx.notify();
                        }
                    })),
                );
            }
            bar = bar.child(
                self.base_icon(div().id("inline-refresh"), Icon::Refresh, refresh_label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        s.inline_reload(loc, &id, selected, cx)
                    })),
            );
        } else {
            let button = self.base_icon(div().id("base-refresh"), Icon::Refresh, refresh_label);
            #[cfg(all(test, windows))]
            let button = smoke::toolbar_point(button, 145000);
            let id = token();
            bar = bar.child(button.on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                if s.refresh_base_view(&id, cx).is_err() {
                    s.status = lang
                        .text(
                            "Завершите правку или дождитесь обновления базы",
                            "Finish editing or wait for the base refresh",
                        )
                        .into();
                    cx.notify();
                }
            })));
        }
        if view.interrupted_range {
            area = area.child(self.range_recovery_banner(at, view, cx));
        }
        let Some(data) = &view.data else {
            return area
                .child(bar)
                .child(lang.text("Чтение базы…", "Loading base…"));
        };
        let doc = match data {
            Err(e) => {
                if let Some(panel) = self.unresolved_base_panel(view, at, cx) {
                    return area.child(bar).child(panel);
                }
                return area.child(bar).child(e.clone());
            }
            Ok(d) => d,
        };
        if !view.source
            && !view.interrupted_range
            && view.mcp_idle()
            && view.selection.is_none()
            && doc.table.is_ok()
            && !view.row_writes.pending()
            && self.workspace.bases
        {
            bar = bar.child(self.base_item_button(view, at, cx));
        }
        if !view.source && self.workspace.properties && !view.interrupted_range {
            bar = self.history_buttons(bar, view, at, doc, cx);
        }
        if let Some(loc) = at
            && !doc.views.is_empty()
            && !view.interrupted_range
            && view.mcp_idle()
            && !view.checking
        {
            let generation = token();
            bar = bar.child(
                self.base_icon(
                    div().id("inline-base-views"),
                    Icon::TabList,
                    lang.text("Выбрать представление", "Choose view"),
                )
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    let _ = s.open_inline_search(loc, &generation, "", true, w, cx);
                })),
            );
        }
        if at.is_none() && self.workspace.recovery_enabled && doc.file_revision().is_some() {
            bar = bar.child(self.base_tool(view, rename::Step::History, cx));
        }
        if doc.table.is_ok() {
            if at.is_none() {
                bar = bar.child(self.base_tool(view, rename::Step::Start, cx))
            } else if !view.source && !view.interrupted_range && view.mcp_idle() && !view.checking {
                let generation = token();
                bar = bar.child(
                    self.base_icon(
                        div().id("inline-base-find"),
                        Icon::Search,
                        lang.text("Найти в базе", "Search in base"),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if let Some(at) = at {
                            let _ = s.open_inline_search(at, &generation, "", false, w, cx);
                        }
                    })),
                );
                let generation = token();
                bar = bar.child(
                    self.base_icon(
                        div().id("inline-base-settings"),
                        Icon::Settings,
                        lang.text("Настройки представления", "View settings"),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        s.embedded_settings(at, &generation, None, w, cx);
                    })),
                );
            }
            let id = token();
            bar = bar.child(
                self.base_icon(
                    div().id("base-source"),
                    if view.source {
                        current_icon
                    } else {
                        Icon::CodeBlock
                    },
                    if view.source {
                        lang.text("Показать представление", "Show view")
                    } else {
                        lang.text("Показать исходник", "Show source")
                    },
                )
                .when(view.source, |d| d.bg(tint))
                .on_click(cx.listener(move |s, _, _, cx| {
                    if at.is_some() {
                        cx.stop_propagation()
                    }
                    if let Some(v) = s.panel_mut(at, &id) {
                        v.cell_load = None;
                        v.selection = None;
                        v.source = !v.source;
                        cx.notify()
                    }
                })),
            );
        }
        if !view.source
            && doc
                .table
                .as_ref()
                .is_ok_and(|t| t.presentation == Presentation::Table && !t.rows.is_empty())
        {
            bar = bar.child(self.range_bar(view, at, cx));
        }
        if !view.source
            && doc
                .table
                .as_ref()
                .is_ok_and(|t| t.group_label.is_some() && !t.rows.is_empty())
        {
            let collapse = !view.folds.any();
            let id = token();
            let version = view.folds.version;
            let (icon, label) = if collapse {
                (
                    Icon::FoldFolders,
                    lang.text("Свернуть все группы", "Collapse all groups"),
                )
            } else {
                (
                    Icon::UnfoldFolders,
                    lang.text("Развернуть все группы", "Expand all groups"),
                )
            };
            bar = bar.child(
                self.base_icon(div().id("base-fold-all"), icon, label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        s.fold_base(at, &id, version, None, collapse, cx);
                    })),
            );
        }
        if doc.link_name().is_some() && self.v.is_base(&path) {
            let id = token();
            let index = view.index;
            bar = bar.child(
                self.base_icon(
                    div().id("copy-base-view-link"),
                    Icon::CopyViewLink,
                    lang.text(
                        "Ссылка на представление · Shift+щелчок для URI CheKakObs",
                        "View link · Shift+click for CheKakObs URI",
                    ),
                )
                .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let vault = s.v.clone();
                    let markdown = s.workspace.links.markdown;
                    let Some(v) = s.panel_mut(at, &id) else {
                        return;
                    };
                    if !id.ptr_eq(&Arc::downgrade(&v.generation))
                        || v.index != index
                        || !v.mcp_idle()
                        || v.checking
                    {
                        return;
                    }
                    let Some(Ok(doc)) = v.data.as_ref() else {
                        return;
                    };
                    let result = if e.modifiers().shift {
                        vault.base_view_uri(&v.path, doc)
                    } else {
                        vault.clipboard_base_view(&v.path, doc, markdown)
                    };
                    s.status = match result {
                        Ok(text) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            lang.text("Ссылка на представление скопирована", "View link copied")
                                .into()
                        }
                        Err(e) => e,
                    };
                    cx.notify();
                })),
            );
        }
        let block = view.source || doc.table.is_err();
        if !block {
            let id = token();
            use vault::bases::CsvSeparator;
            let separator = view.csv_separator;
            let (next, label) = match separator {
                CsvSeparator::Comma => (
                    CsvSeparator::Semicolon,
                    lang.text(
                        "CSV с запятой. Переключить на точку с запятой",
                        "CSV with commas. Switch to semicolons",
                    ),
                ),
                CsvSeparator::Semicolon => (
                    CsvSeparator::Comma,
                    lang.text(
                        "CSV с точкой с запятой. Переключить на запятую",
                        "CSV with semicolons. Switch to commas",
                    ),
                ),
            };
            let current = id.clone();
            let formatted = view.csv_formatted();
            let hint = if formatted {
                lang.text(
                    "Экспортировать все строки с форматами столбцов, включая свёрнутые, в CSV…",
                    "Export all formatted rows including collapsed groups to CSV…",
                )
            } else {
                lang.text(
                    "Экспортировать все строки, включая свёрнутые, в новый файл CSV…",
                    "Export all rows including collapsed groups to a new CSV file…",
                )
            };
            let summaries_hint = lang.text(
                "Экспортировать сводки всех групп в CSV…",
                "Export summaries for all groups to CSV…",
            );
            for (scope, key, caption, hint) in [
                (CsvScope::View, "base-export-csv", "CSV", hint),
                (
                    CsvScope::Summaries,
                    "base-export-summaries",
                    "Σ CSV",
                    summaries_hint,
                ),
            ] {
                if scope == CsvScope::Summaries
                    && !doc.table.as_ref().is_ok_and(|t| !t.summaries.is_empty())
                {
                    continue;
                }
                let id = id.clone();
                bar = bar.child(
                    div()
                        .id(key)
                        .role(Role::Button)
                        .aria_label(hint)
                        .text_xs()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .child(caption)
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            let vault = s.v.clone();
                            let Some(v) = s.panel_mut(at, &id) else {
                                return;
                            };
                            if id.ptr_eq(&Arc::downgrade(&v.generation))
                                && separator == v.csv_separator
                                && formatted == v.csv_formatted()
                                && let Err(message) = v.start_csv(vault, scope, cx)
                            {
                                s.status = message.into();
                                cx.notify();
                            }
                        })),
                );
            }
            bar = bar.child(
                div()
                    .id("base-csv-separator")
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(tint)
                    .child(separator.symbol().to_string())
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(v) = s.panel_mut(at, &current)
                            && current.ptr_eq(&Arc::downgrade(&v.generation))
                            && v.csv_separator == separator
                            && v.set_csv_separator(next, cx).is_err()
                        {
                            s.status = lang
                                .text(
                                    "Дождитесь окончания экспорта или обновления базы",
                                    "Wait for export or refresh to finish",
                                )
                                .into();
                            cx.notify();
                        }
                    })),
            );
            if doc
                .table
                .as_ref()
                .is_ok_and(|t| t.presentation == Presentation::Table)
            {
                let (title, hint) = if formatted {
                    (
                        lang.text("Вид", "Display"),
                        lang.text(
                            "CSV с форматами столбцов. Переключить на исходные значения",
                            "CSV uses column formats. Switch to original values",
                        ),
                    )
                } else {
                    (lang.text("Данные", "Raw"), lang.text(
                        "CSV с исходными значениями. Применить форматы столбцов, включая округление",
                        "CSV uses original values. Apply column formats, including rounding"))
                };
                let stamp = token();
                bar = bar.child(
                    div()
                        .id("base-csv-values")
                        .role(Role::Button)
                        .aria_label(hint)
                        .text_xs()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(tint)
                        .child(title)
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(v) = s.panel_mut(at, &stamp)
                                && stamp.ptr_eq(&Arc::downgrade(&v.generation))
                                && v.csv_formatted() == formatted
                                && v.set_csv_formatted(!formatted, cx).is_err()
                            {
                                s.status = lang
                                    .text(
                                        "Дождитесь окончания экспорта или обновления базы",
                                        "Wait for export or refresh to finish",
                                    )
                                    .into();
                                cx.notify();
                            }
                        })),
                );
            }
        }
        for markdown in [false, true] {
            if block && markdown {
                continue;
            }
            let id = token();
            let (button, icon, label) = if block {
                (
                    "copy-base-block",
                    Icon::CopyBlock,
                    lang.text(
                        "Копировать базу как блок Markdown",
                        "Copy base as Markdown block",
                    ),
                )
            } else if markdown {
                (
                    "copy-base-markdown",
                    Icon::CodeBlock,
                    lang.text(
                        "Копировать все строки, включая свёрнутые, как таблицу Markdown",
                        "Copy all rows including collapsed groups as a Markdown table",
                    ),
                )
            } else {
                (
                    "copy-base-tsv",
                    Icon::Table,
                    lang.text(
                        "Копировать все строки, включая свёрнутые (TSV)",
                        "Copy all rows including collapsed groups (TSV)",
                    ),
                )
            };
            bar = bar.child(
                self.base_icon(div().id(button), icon, label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        let vault = s.v.clone();
                        let Some(v) = s.panel_mut(at, &id) else {
                            return;
                        };
                        if !id.ptr_eq(&Arc::downgrade(&v.generation)) || !v.mcp_idle() || v.checking
                        {
                            return;
                        }
                        let Some(Ok(doc)) = v.data.as_ref() else {
                            return;
                        };
                        if block != (v.source || doc.table.is_err()) {
                            return;
                        }
                        if doc
                            .file_revision()
                            .is_some_and(|r| vault.base_changed(&v.path, r))
                        {
                            s.status = lang
                                .text(
                                    "Обновите базу перед копированием",
                                    "Refresh the base before copying",
                                )
                                .into();
                        } else {
                            let result = if block {
                                vault::base_markdown(&doc.source)
                            } else {
                                doc.table.as_ref().map_err(Clone::clone).and_then(|table| {
                                    let text = if markdown {
                                        table.clipboard_markdown()
                                    } else {
                                        table.clipboard_tsv()
                                    };
                                    text.map_err(String::from)
                                })
                            };
                            s.status = match result {
                                Ok(text) => {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                    if block {
                                        lang.text("Блок базы скопирован", "Base block copied")
                                            .into()
                                    } else if markdown {
                                        lang.text(
                                            "Скопирована таблица Markdown",
                                            "Markdown table copied",
                                        )
                                        .into()
                                    } else {
                                        lang.text(
                                            "Строки базы скопированы в TSV",
                                            "Base rows copied as TSV",
                                        )
                                        .into()
                                    }
                                }
                                Err(e) => e,
                            };
                        }
                        cx.notify();
                    })),
            );
        }
        area = area.child(bar);
        if let Some(message) = &view.external {
            area = area.child(div().text_color(self.accent()).child(message.clone()))
        }
        let scroll = view.choices.clone();
        let geometry = view.choice_geometry.clone();
        let selected = view.index;
        let mut choices = div()
            .on_children_prepainted(move |_, w, cx| {
                let Some(tab) = scroll.bounds_for_item(selected) else {
                    return;
                };
                let row = scroll.bounds();
                let metrics = (
                    selected,
                    row.size.width,
                    tab.left() - row.left(),
                    tab.size.width,
                );
                // Reveal a newly selected or resized tab without fighting manual scrolling.
                if !cx.has_active_drag() && geometry.replace(Some(metrics)) != Some(metrics) {
                    let x = tab.left() + scroll.offset().x;
                    if x < row.left() || x + tab.size.width > row.right() {
                        scroll.scroll_to_item(selected);
                        w.request_animation_frame();
                    }
                }
            })
            .id("base-views")
            .track_scroll(&view.choices)
            .flex()
            .flex_none()
            .overflow_x_scroll()
            .gap_1();
        let repeated = repeated_views(doc);
        for (i, name) in doc.views.iter().enumerate() {
            let (icon, kind) = view_label(doc, i, lang);
            let number = repeated
                .contains(name.as_str())
                .then(|| format!("#{}", i + 1));
            let title = match &number {
                Some(n) => format!("{name} · {kind} · {n}"),
                None => format!("{name} · {kind}"),
            };
            let id = token();
            choices = choices.child(
                div()
                    .id(("base-view", i))
                    .when(
                        at.is_none()
                            && doc.views.len() > 1
                            && doc.table.is_ok()
                            && view.edit.is_none()
                            && view.external.is_none(),
                        |d| self.view_move_target(d, view, i, name, cx),
                    )
                    .when(at == Some((Host::Pane(PaneTarget::Active), 0)), |d| {
                        #[cfg(all(test, windows))]
                        let d = smoke::toolbar_point(d, 189200 + i);
                        d
                    })
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .px_2()
                    .h(px(28.))
                    .max_w(px(220.))
                    .flex()
                    .items_center()
                    .flex_none()
                    .rounded_md()
                    .cursor_pointer()
                    .when(i == view.index, |d| d.bg(tint))
                    .when(i != view.index, |d| d.text_color(self.muted_text()))
                    .hover(move |d| d.bg(tint))
                    .tooltip({
                        move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                        }
                    })
                    .gap_1()
                    .child(self.glyph(icon, 14.))
                    .when(doc.view_issue(i).is_some(), |d| {
                        d.child(div().flex_none().text_color(self.accent()).child("!"))
                    })
                    .child(div().min_w_0().truncate().child(name.clone()))
                    .when_some(number, |d, n| {
                        d.child(div().flex_shrink_0().text_xs().child(n))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(loc) = at {
                            cx.stop_propagation();
                            s.inline_reload(loc, &id, Some(i), cx)
                        } else {
                            s.choose_tab_view(&id, i, w, cx)
                        }
                    })),
            );
        }
        if at.is_none() && !doc.views.is_empty() {
            let mut strip = div()
                .flex()
                .flex_wrap()
                .flex_none()
                .items_center()
                .gap_1()
                .child(self.base_tool(view, rename::Step::Search, cx));
            if doc.table.is_ok() {
                strip = strip
                    .child(self.base_tool(view, rename::Step::Add, cx))
                    .child(self.base_tool(view, rename::Step::Duplicate, cx))
                    .when(doc.views.len() > 1, |d| {
                        d.child(self.base_tool(
                            view,
                            rename::Step::Move(view.index, view.index),
                            cx,
                        ))
                        .child(self.base_tool(
                            view,
                            rename::Step::Remove,
                            cx,
                        ))
                    })
                    .child(self.base_tool(view, rename::Step::Filters, cx))
                    .child(self.base_tool(view, rename::Step::Sort, cx))
                    .child(self.base_tool(view, rename::Step::Grouping, cx))
                    .when(
                        doc.table
                            .as_ref()
                            .is_ok_and(|t| t.presentation == Presentation::Table),
                        |d| {
                            d.child(self.base_tool(view, rename::Step::Width(0, None), cx))
                                .child(self.base_tool(view, rename::Step::Summaries, cx))
                        },
                    )
                    .when(
                        doc.table
                            .as_ref()
                            .is_ok_and(|t| t.presentation != Presentation::Table),
                        |d| d.child(self.base_tool(view, rename::Step::Appearance, cx)),
                    )
                    .child(self.base_tool(view, rename::Step::Columns, cx))
                    .child(self.base_tool(view, rename::Step::Formula, cx))
                    .child(self.base_tool(view, rename::Step::Rows, cx));
            }
            area = area.child(strip).child(choices);
        } else {
            area = area.child(choices);
        }
        if view.source || doc.table.is_err() {
            if let Err(e) = &doc.table {
                let detail = if doc.view_issue(view.index).is_some() {
                    view_label(doc, view.index, lang).1
                } else {
                    e.clone()
                };
                area = area.child(format!(
                    "{} · {detail}",
                    lang.text("Представление недоступно", "View unavailable")
                ));
                // Switching views requires an explicit click. Never rewrite a
                // saved selection or an embed anchor just because rendering failed.
                if doc.view_issue(view.index).is_some()
                    && view.external.is_none()
                    && let Some(i) = (0..doc.views.len()).find(|&i| doc.view_issue(i).is_none())
                {
                    let id = token();
                    let title = format!(
                        "{} · #{} {}",
                        lang.text("Открыть представление", "Open view"),
                        i + 1,
                        doc.views[i]
                    );
                    area = area.child(
                        div()
                            .id("base-alternative-view")
                            .role(Role::Button)
                            .aria_label(title.clone())
                            .cursor_pointer()
                            .text_color(self.accent())
                            .truncate()
                            .child(title)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                if let Some(loc) = at {
                                    s.inline_reload(loc, &id, Some(i), cx)
                                } else {
                                    s.choose_tab_view(&id, i, w, cx)
                                }
                            })),
                    );
                }
            }
            return area.child(
                div()
                    .id("base-raw")
                    .track_scroll(&view.raw_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .p_3()
                    .bg(panel)
                    .map(crate::fonts::code_style)
                    .whitespace_nowrap()
                    .child(doc.source.clone()),
            );
        }
        let table = doc.table.as_ref().unwrap();
        let total = table.rows.len();
        let lanes = (table.kanban
            && view.selection.is_none()
            && self.workspace.bases
            && view.external.is_none())
        .then_some((view, at));
        // Formula and computed file properties can be reordered through
        // the grouping menu only, never by dragging their headers.
        let draggable = lanes.filter(|_| table.kanban_folder() || table.kanban_key().is_some());
        if lanes.is_some() && view.mcp_idle() {
            let generation = token();
            let title = if let Some(label) = table.group_label.as_ref() {
                format!("{} · {label}", lang.text("Колонки", "Columns"))
            } else {
                lang.text(
                    "Выбрать свойство для колонок",
                    "Choose a property for columns",
                )
                .to_owned()
            };
            let hover = self.chrome_hover();
            area = area.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child(
                        div()
                            .id("kanban-columns")
                            .role(Role::Button)
                            .aria_label(title.clone())
                            .cursor_pointer()
                            .rounded_md()
                            .flex()
                            .gap_1()
                            .items_center()
                            .min_w_0()
                            .px_2()
                            .py_1()
                            .text_color(self.accent())
                            .hover(move |d| d.bg(hover))
                            .child(self.glyph(Icon::SelectColumns, 15.))
                            .child(div().truncate().child(title))
                            .on_click(cx.listener(move |desk, _, w, cx| {
                                cx.stop_propagation();
                                if !desk.panel_mut(at, &generation).is_some_and(|v| {
                                    v.mcp_idle() && !v.source && v.selection.is_none()
                                }) {
                                    return;
                                }
                                if at.is_some() {
                                    desk.open_embedded_lanes(at, &generation, None, w, cx);
                                } else {
                                    desk.rename_step(rename::Step::Grouping, w, cx);
                                }
                            })),
                    )
                    .when(
                        draggable.is_some() && table.group_choices.values.len() > 1,
                        |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(self.muted_text())
                                    .min_w_0()
                                    .truncate()
                                    .child(lang.text(
                                        "Перетащите заголовок для ручной сортировки",
                                        "Drag a header to set manual order",
                                    )),
                            )
                        },
                    ),
            );
        }
        let movable = lanes.filter(|_| {
            table.kanban_folder() || (self.workspace.properties && table.kanban_key().is_some())
        });
        let (grid, card_width, board) = view.card_grid(div(), table, cx);
        let mut grid = grid
            .id(("base-grid", view.offset))
            .track_scroll(&view.scroll)
            .flex_1()
            .min_h_0()
            .overflow_scroll();
        if let Some(selection) = &view.selection {
            grid = self.range_keys(grid, view, at, selection, cx);
        }
        let widths = view.displayed_widths(table);
        let width = widths.iter().sum::<f32>();
        let cell = |i: usize, text: &str| {
            div()
                .w(px(widths[i]))
                .flex_none()
                .border_r_1()
                .border_color(line)
                .px_3()
                .py_2()
                .truncate()
                .child(text.to_owned())
        };
        let row = || div().flex().w(px(width)).border_b_1().border_color(line);
        let summary = |start: usize, cells: &[String]| {
            row()
                .when(table.kanban, |d| d.w_full().flex_col())
                .bg(panel)
                .text_sm()
                .children(cells.iter().enumerate().map(|(i, value)| {
                    let formatted = table.summary_display(i, value, view.column_format(table, i));
                    let label = summary_text(formatted.as_deref().unwrap_or(value), lang);
                    let tip = if label.is_empty() {
                        format!(
                            "{} · {}",
                            lang.text("Добавить сводку", "Add summary"),
                            table.headers[i]
                        )
                    } else {
                        format!("{} · {label}", table.headers[i])
                    };
                    cell(i, &label)
                        .when(table.kanban, |d| d.w_full().py_1())
                        .id(("base-summary", start * table.headers.len() + i))
                        .map(|d| {
                            let generation = token();
                            d.cursor_pointer()
                                .hover(move |d| d.bg(tint))
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    s.choose_column_summary(at, &generation, i, w, cx);
                                }))
                        })
                }))
        };
        let mut pinned = None;
        if table.presentation == Presentation::Table {
            let headings = row().bg(panel).font_weight(FontWeight::SEMIBOLD).children(
                table.headers.iter().enumerate().map(|(i, h)| {
                    let id = token();
                    let arrow = match view.sort {
                        Some((k, false)) if k == i => " ↑",
                        Some((k, true)) if k == i => " ↓",
                        _ => "",
                    };
                    let title = match &view.resize {
                        Some(drag) if drag.column == i => format!("{} px · {h}", drag.current),
                        _ => view.column_title(table, i, h, arrow),
                    };
                    let pick = self.header_pick(view, at, i);
                    let (selected, full) = view.header_selection(i);
                    let header = cell(i, &title)
                        .when(selected, |d| d.bg(tint))
                        .when(full, |d| d.text_color(self.accent()))
                        .id(("base-column", i))
                        .role(Role::Button)
                        .aria_label(title.clone())
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(lang.text(
                                "Ctrl/Cmd — столбец · Shift — диапазон · Перетащите для перемещения · Щелчок — сортировка · Правая кнопка — формат и настройки",
                                "Ctrl/Cmd to select · Shift to extend · Drag to move · Click to sort · Right-click for display format and settings"
                            )).build(w, cx)
                        })
                        .when(i == 0, |d| {
                            #[cfg(all(test, windows))]
                            let d = smoke::toolbar_point(d, 188520);
                            d
                        })
                        .cursor_pointer()
                        .hover(move |d| d.bg(tint))
                        .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                            let modifiers = e.modifiers();
                            if modifiers.shift || modifiers.control || modifiers.platform {
                                pick(s, modifiers.shift, w, cx);
                                return;
                            }
                            if at.is_some() {
                                cx.stop_propagation()
                            }
                            if let Some(v) = s.panel_mut(at, &id)
                                && id.ptr_eq(&Arc::downgrade(&v.generation))
                                && v.set_order(match v.sort {
                                    Some((c, true)) if c == i => None,
                                    Some((c, false)) if c == i => Some((i, true)),
                                    _ => Some((i, false)),
                                })
                            {
                                cx.notify()
                            }
                        }));
                    let header = self.column_move_target(header, view, at, i, h, cx);
                    let header = self.column_context_menu(header, view, at, i, table, cx);
                    div()
                        .relative()
                        .flex_none()
                        .child(header)
                        .child(self.width_handle(view, at, i, cx))
                }),
            );
            pinned = Some(view.pinned_header(headings));
        }
        let mut grid = cards::Flow::new(grid, board);
        let mut hidden = false;
        for (i, item) in table.rows.iter().enumerate().skip(view.offset).take(PAGE) {
            if let Some(strip) = self.empty_group_strip(table, i, draggable, cx) {
                grid = grid.empty(strip, table.empty_groups_before(i).len());
            }
            if let Some(group) = item.group.as_deref()
                && (i == view.offset || !table.rows[i - 1].same_group(item))
            {
                grid = grid.next();
                let label = table.group_label.as_deref().unwrap_or_default();
                let formatted = table
                    .group_column()
                    .and_then(|col| table.group_display(item, view.column_format(table, col)));
                let group = formatted.as_deref().unwrap_or(group);
                let value = if group.is_empty() {
                    lang.text("Без значения", "No value")
                } else {
                    group
                };
                let range = table.group_range(i).expect("grouped row");
                hidden = view.folds.hidden(table, i);
                let collapse = !hidden;
                let id = token();
                let version = view.folds.version;
                let title = if table.kanban {
                    value.to_owned()
                } else {
                    format!("{label}  ·  {value}")
                };
                let tip = format!(
                    "{} · {title} ({})",
                    if hidden {
                        lang.text("Развернуть группу", "Expand group")
                    } else {
                        lang.text("Свернуть группу", "Collapse group")
                    },
                    range.len()
                );
                let hover = self.chrome_hover();
                grid = grid.child(
                    div()
                        .id(("base-group", i))
                        .when_some(
                            draggable.zip(table.row_group_choice(i)),
                            |d, ((v, at), choice)| {
                                self.column_move_target(d, v, at, choice, value, cx)
                            },
                        )
                        .when_some(movable.zip(table.row_group_choice(i)), |d, (v, choice)| {
                            kanban::drop_zone(d, v, choice, self, cx)
                        })
                        .role(Role::Button)
                        .aria_label(tip.clone())
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .bg(tint)
                        .hover(move |d| d.bg(hover))
                        .px_2()
                        .py_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .w_full()
                        .flex_none()
                        .child(self.glyph(
                            if hidden {
                                Icon::ChevronRight
                            } else {
                                Icon::ChevronDown
                            },
                            15.,
                        ))
                        .child(
                            if item.group_icons.is_empty() && item.group_html.is_empty() {
                                div().min_w_0().truncate().child(title)
                            } else {
                                div()
                                    .flex()
                                    .items_center()
                                    .min_w_0()
                                    .when(!table.kanban, |d| d.child(format!("{label}  ·  ")))
                                    .child(self.formula_strip(
                                        value,
                                        &item.group_icons,
                                        &item.group_html,
                                        self.normal_text(),
                                        17.,
                                    ))
                            },
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_sm()
                                .text_color(self.muted_text())
                                .child(range.len().to_string()),
                        )
                        .when_some(
                            movable.zip(
                                table
                                    .row_group_choice(i)
                                    .filter(|&c| table.can_create_in_lane(c, &self.workspace)),
                            ),
                            |d, (v, choice)| {
                                d.child(self.card_button(v, choice, kanban::CreateAt::Header, cx))
                            },
                        )
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            s.fold_base(at, &id, version, Some(i), collapse, cx);
                        })),
                );
                if !hidden
                    && let Some((board, choice)) = movable.zip(table.row_group_choice(i))
                    && table.can_create_in_lane(choice, &self.workspace)
                {
                    grid = grid.with_footer(self.card_button(
                        board,
                        choice,
                        kanban::CreateAt::Bottom,
                        cx,
                    ));
                }
                if !hidden
                    && let Some((start, values)) = table.summaries.range(..=i).next_back()
                    && table.rows[*start].same_group(item)
                {
                    grid = grid.child(summary(*start, values));
                }
            }
            if hidden {
                continue;
            }
            let path = item.path.clone();
            let open = self.base_row_available(&path);
            let tip = if at.is_none()
                && self.workspace.properties
                && self.v.contains_note(&path)
                && (0..table.headers.len()).any(|col| table.note_key(col).is_some())
            {
                format!(
                    "{path} · {}",
                    lang.text(
                        "ПКМ по свойству для изменения",
                        "Right-click a property to edit"
                    )
                )
            } else {
                path.clone()
            };
            let tip = if open && view.selection.is_none() {
                format!(
                    "{tip}
{}",
                    self.base_placement_tip(&path)
                )
            } else {
                tip
            };
            let linked = |column: usize, field: Div| {
                let frame = || {
                    if table.presentation == Presentation::Table {
                        div()
                            .w(px(widths[column]))
                            .flex_none()
                            .border_r_1()
                            .border_color(line)
                            .px_3()
                            .py_2()
                            .overflow_hidden()
                    } else {
                        div().max_w_full()
                    }
                };
                let field = if let Some(images) = item.image_cells.get(&column) {
                    frame().child(self.formula_images(view, at, i, column, item, images, cx))
                } else if item.icon_cells.contains_key(&column)
                    || item.html_cells.contains_key(&column)
                {
                    let icons = item
                        .icon_cells
                        .get(&column)
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    let runs = item
                        .html_cells
                        .get(&column)
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    let color = if item.link_cells.contains_key(&column) {
                        self.accent()
                    } else {
                        self.normal_text()
                    };
                    frame().child(
                        self.formula_strip(&item.cells[column], icons, runs, color, 17.)
                            .id(("base-icons", column)),
                    )
                } else {
                    field
                };
                if let Some(selection) = &view.selection {
                    return self.range_cell(field, view, at, selection, i, column, cx);
                }
                let field = if at.is_none()
                    && self.workspace.properties
                    && table.note_key(column).is_some()
                    && self.v.contains_note(&item.path)
                {
                    let id = token();
                    let expected = item.path.clone();
                    field.on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            s.begin_base_cell(&id, i, column, &expected, w, cx)
                        }),
                    )
                } else {
                    field
                };
                self.base_field(field, view, at, i, column, item, cx)
            };
            let entry = match &table.presentation {
                Presentation::Table => {
                    row().children(item.cells.iter().enumerate().map(|(column, _)| {
                        let text = view.column_format(table, column).text(item, column);
                        linked(
                            column,
                            cell(column, &text)
                                .when(item.cell_number(column).is_some(), |d| d.text_right()),
                        )
                    }))
                }
                Presentation::List {
                    marker,
                    indent,
                    separator,
                } => {
                    let prefix = match marker {
                        Marker::Bullet => "•  ".to_string(),
                        Marker::Number => format!("{}.  ", i + 1),
                        Marker::None => String::new(),
                    };
                    let mut lines = div().px_3().py_2().rounded_md();
                    if *indent {
                        lines = lines.child(
                            div()
                                .flex()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(prefix)
                                .child(linked(0, div().min_w_0().child(item.cells[0].clone()))),
                        );
                        for (column, value) in item
                            .cells
                            .iter()
                            .enumerate()
                            .skip(1)
                            .filter(|(_, v)| !v.is_empty())
                        {
                            lines = lines.child(
                                div()
                                    .pl_6()
                                    .py_1()
                                    .child(linked(column, div().child(value.clone()))),
                            )
                        }
                    } else if !item.link_cells.is_empty()
                        || !item.image_cells.is_empty()
                        || !item.icon_cells.is_empty()
                        || !item.html_cells.is_empty()
                        || (at.is_none() && self.workspace.properties)
                    {
                        let mut parts = div().flex().flex_wrap().items_start().child(prefix);
                        let mut first = true;
                        for (column, value) in
                            item.cells.iter().enumerate().filter(|(_, v)| !v.is_empty())
                        {
                            if !first {
                                parts = parts.child(separator.clone());
                            }
                            first = false;
                            parts = parts
                                .child(linked(column, div().max_w_full().child(value.clone())));
                        }
                        lines = lines.child(parts);
                    } else {
                        lines = lines.child(
                            prefix
                                + &item
                                    .cells
                                    .iter()
                                    .filter(|v| !v.is_empty())
                                    .map(String::as_str)
                                    .collect::<Vec<_>>()
                                    .join(separator),
                        )
                    }
                    lines
                }
                Presentation::Cards {
                    width,
                    aspect,
                    contain,
                } => {
                    let mut card = div()
                        .w(px(card_width.unwrap_or(*width)))
                        .max_w_full()
                        .flex_none()
                        .bg(panel)
                        .border_1()
                        .border_color(line)
                        .rounded_lg()
                        .overflow_hidden();
                    if let Some(cover) = &item.cover {
                        let mut frame = self.base_cover_frame(cover, *aspect, *contain);
                        if let Cover::Image(image) | Cover::Remote(image) = cover
                            && (matches!(cover, Cover::Image(_)) || self.can_load_image(image))
                        {
                            frame = frame
                                .relative()
                                .child(self.cover_button(view, at, i, &item.path, image, None, cx));
                        }
                        card = card.child(frame);
                    }
                    let mut fields = div().p_3().flex().flex_col().gap_2();
                    for (n, (name, value)) in table.headers.iter().zip(&item.cells).enumerate() {
                        if n == 0 {
                            fields = fields.child(linked(
                                n,
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(value.clone()),
                            ))
                        } else if !value.is_empty() {
                            fields = fields.child(
                                div()
                                    .text_sm()
                                    .child(div().opacity(0.65).truncate().child(name.clone()))
                                    .child(linked(n, div().truncate().child(value.clone()))),
                            )
                        }
                    }
                    card.child(fields)
                }
            };
            let entry = self.range_row(entry, view, i);
            let entry = if at.is_none()
                && self.workspace.properties
                && self.workspace.bases
                && view.external.is_none()
                && table.presentation != Presentation::Table
                && self.v.contains_note(&path)
            {
                self.with_empty_fields(entry, view, table, i, cx)
            } else {
                entry
            };
            grid = grid.child(
                entry
                    .id(("base-row", i))
                    .when_some(movable, |d, v| kanban::card(d, v, table, i, self, cx))
                    .when(view.found.as_ref() == Some(&item.path), |d| {
                        d.bg(tint)
                            .when(table.presentation != Presentation::Table, |d| d.border_1())
                            .border_color(self.accent())
                    })
                    .when(
                        at == Some((Host::Pane(PaneTarget::Active), 0)) && i == 1,
                        |d| {
                            #[cfg(all(test, windows))]
                            let d = smoke::toolbar_point(d, 189339);
                            d
                        },
                    )
                    .hover(move |d| d.bg(tint))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .when(open && view.selection.is_none(), |d| {
                        let id = token();
                        d.cursor_pointer()
                            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                cx.stop_propagation();
                                if !s.panel_mut(at, &id).is_some_and(|v| {
                                    id.ptr_eq(&Arc::downgrade(&v.generation))
                                        && !v.source
                                        && v.selection.is_none()
                                        && (v.offset..v.offset + PAGE).contains(&i)
                                        && v.data
                                            .as_ref()
                                            .and_then(|d| d.as_ref().ok())
                                            .and_then(|d| d.table.as_ref().ok())
                                            .is_some_and(|t| {
                                                t.rows.get(i).is_some_and(|r| r.path == path)
                                                    && !v.folds.hidden(t, i)
                                            })
                                }) {
                                    return;
                                }
                                let opening =
                                    crate::search_panel::SearchOpen::from_modifiers(e.modifiers());
                                s.place_base_target(
                                    at,
                                    path.clone(),
                                    String::new(),
                                    opening,
                                    w,
                                    cx,
                                );
                            }))
                    }),
            );
        }
        if view.offset + PAGE >= total
            && let Some(strip) = self.empty_group_strip(table, total, draggable, cx)
        {
            grid = grid.empty(strip, table.empty_groups_before(total).len());
        }
        if (table.group_label.is_none() || total == 0)
            && view.offset + PAGE >= total
            && let Some(s) = table.summaries.get(&0)
        {
            grid = grid.child(summary(0, s));
        }
        let mut footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .gap_y_1()
            .child(format!("{} · {total}", lang.text("Строк", "Rows")))
            .when(view.folds.any(), |d| {
                d.child(div().text_sm().text_color(self.muted_text()).child(format!(
                    "{} · {}",
                    lang.text("Скрыто", "Hidden"),
                    view.folds.hidden_rows
                )))
            });
        if total > PAGE {
            footer = footer.child(div().text_sm().text_color(self.muted_text()).child(format!(
                "{} {}/{}",
                lang.text("Страница", "Page"),
                view.offset / PAGE + 1,
                total.div_ceil(PAGE)
            )));
        }
        if table.incomplete_yaml > 0 {
            footer = footer.child(format!(
                "{} · {}",
                lang.text("Не прочитан YAML", "Unread YAML"),
                table.incomplete_yaml
            ))
        }
        if table.incomplete_backlinks > 0 {
            footer = footer.child(format!(
                "{} · {}",
                lang.text(
                    "Обратные ссылки неполны · не прочитано источников",
                    "Incomplete backlinks · unread sources"
                ),
                table.incomplete_backlinks
            ))
        }
        if table.skipped > 0 {
            footer = footer.child(format!(
                "{} · {}",
                lang.text("Пропущено файлов", "Skipped files"),
                table.skipped
            ))
        }
        for (i, label) in [
            lang.text("← Назад", "← Previous"),
            lang.text("Далее →", "Next →"),
        ]
        .into_iter()
        .enumerate()
        {
            if (i == 0 && view.offset > 0) || (i == 1 && view.offset + PAGE < total) {
                let button = div()
                    .id(("base-page", i))
                    .when(i == 1, |d| {
                        #[cfg(all(test, windows))]
                        let d = smoke::toolbar_point(d, 188521);
                        d
                    })
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .hover(move |d| d.bg(tint))
                    .role(Role::Button)
                    .aria_label(label)
                    .child(label);
                footer = footer.child(self.range_page_button(view, at, i == 1, button, cx));
            }
        }
        let mut grid = grid.finish();
        if let Some(header) = pinned {
            // Reserve horizontal extent even when every group is collapsed or
            // there are no results. A trailing spacer leaves row indices intact.
            grid = grid.child(div().flex_none().h(px(0.)).w(px(width)));
            area = area.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(header)
                    .child(grid),
            );
        } else {
            area = area.child(grid);
        }
        if let Some(
            page @ cell_links::Page {
                position: (index, column, _),
                ..
            },
        ) = view.link_page
            && let Some((_, links)) = view.visible_links(index, column)
            && !links.is_empty()
        {
            area =
                area.child(self.base_link_panel(view, at, page, &table.headers[column], links, cx));
        }
        area.child(footer)
    }
}

impl Desk {
    fn base_cover_frame(&self, cover: &Cover, aspect: f32, contain: bool) -> Div {
        let frame = div()
            .w_full()
            .aspect_ratio(aspect)
            .bg(self.selected())
            .flex()
            .items_center()
            .justify_center();
        match cover {
            Cover::Color(c) => frame.bg(rgb(*c)),
            Cover::Remote(url) => self.remote_cover_frame(frame, url, contain),
            Cover::Unavailable => frame.text_sm().child(
                self.appearance
                    .language
                    .text("Нет локальной обложки", "No local cover"),
            ),
            Cover::Image(path) => {
                if let Some((data, _)) = self.pictures.board_image(path) {
                    frame.child(img(data).size_full().object_fit(if contain {
                        ObjectFit::Contain
                    } else {
                        ObjectFit::Cover
                    }))
                } else {
                    frame.p_2().text_sm().child(
                        self.pictures
                            .board_error(path)
                            .unwrap_or(self.appearance.language.text("Загрузка…", "Loading…"))
                            .to_owned(),
                    )
                }
            }
        }
    }
}
