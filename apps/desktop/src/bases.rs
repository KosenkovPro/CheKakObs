use super::*;
mod cell;
mod cards;
mod folds;
mod find;
pub(crate) use cell::CellPlan;
mod cell_links;
mod selection;
pub(crate) use selection::{DefinitionPlan, PastePlan, PropertySteps};
mod create;
mod embedded;
mod empty;
mod mcp;
mod refresh;
pub(super) use create::InsertTarget;
mod rename;
pub(crate) use embedded::{AnchorEdit, Host, WindowAction};
pub(crate) use embedded::{InlineBases, WindowBlocks};
use vault::bases::{Cover, Document, Marker, Presentation};

// Keep the saved label intact. Only ambiguous captions get a visible
// one-based position, shared by the picker and tab strip.
fn repeated_views(doc: &Document) -> std::collections::BTreeSet<&str> {
    let mut seen = std::collections::BTreeSet::new();
    doc.views.iter().map(String::as_str).filter(|name| !seen.insert(*name)).collect()
}

fn view_style(kind: Option<&str>, lang: vault::UiLanguage) -> (Icon, &'static str) {
    match kind {
        Some("table") => (Icon::Table, lang.text("Таблица", "Table")),
        Some("cards") => (Icon::Cards, lang.text("Карточки", "Cards")),
        Some("list") => (Icon::PropertyList, lang.text("Список", "List")),
        _ => (Icon::Layout, lang.text("Другой тип", "Other view type")),
    }
}

pub(crate) fn summary_text(value:&str,lang:vault::UiLanguage)->String {
    if lang == vault::UiLanguage::Ru {
        rename::summaries::label(value)
    } else {
        value.strip_suffix(" · ").map_or_else(||value.to_owned(),|name|format!("{name} · —"))
    }
}

use vault::bases::PAGE_SIZE as PAGE;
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
    folds: folds::Folds,
    interrupted_range: bool,
    history_focus: Option<FocusHandle>,
    paste: Option<std::rc::Rc<PastePlan>>,
    summary: Option<selection::summary::Panel>,
    selection: Option<selection::Selection>,
    link_page: Option<(usize, usize, usize)>,
    pub scroll: ScrollHandle,
    pub choices: ScrollHandle,
    raw_scroll: ScrollHandle,
    choice_geometry: std::rc::Rc<std::cell::Cell<Option<(usize, Pixels, Pixels, Pixels)>>>,
    cards: cards::Shared,
    pub images: Arc<Vec<String>>,
    generation: Arc<()>,
    tree: std::sync::Weak<Vault>,
    checking: bool,
    external: Option<String>,
}
impl View {
    fn move_page(&mut self, offset: usize) {
        self.found = None;
        self.cell_load = None;
        self.offset = offset;
        self.refresh_images();
        self.scroll = ScrollHandle::default();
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
    fn capture(&self, state: &mut vault::BaseState) {
        if state.view != self.index {
            state.view = self.index;
            state.view_name = None;
            state.position = None
        }
        if let Some(Ok(doc)) = &self.data
            && doc.table.is_ok()
        {
            state.view_name = doc.saved_view_name().map(str::to_owned);
            let p = self.scroll.offset();
            state.position = doc.position_with_folds(
                self.sort,
                self.offset,
                [p.x, p.y].map(|v| (-f32::from(v)).round() as u16),
                self.folds.capture(doc),
            );
        }
    }
    fn refresh_images(&mut self) {
        self.cards = Default::default();
        self.resize = None;
        self.paste = None;
        self.summary = None;
        self.selection = None;
        self.link_page = None;
        let mut paths = Vec::new();
        if let Some(Ok(doc)) = &self.data
            && let Ok(table) = &doc.table
        {
            for (i, item) in table.rows.iter().enumerate().skip(self.offset).take(PAGE) {
                if self.folds.hidden(table, i) { continue; }
                if let Some(Cover::Image(p)) = &item.cover
                    && !paths.contains(p)
                {
                    paths.push(p.clone());
                    if paths.len() == 32 {
                        break;
                    }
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
    pub(super) fn show_base(
        &mut self,
        path: String,
        selected: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_base_selection(path, selected, None, w, cx)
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
                if index != b.view {
                    b.view = index;
                    b.position = None;
                }
            }
            b.clone()
        } else {
            let state = vault::BaseState {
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
        self.base = Some(Self::load_selection(self.v.clone(), &state, name, cx));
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
        name: Option<String>,
        cx: &mut Context<Self>,
    ) -> View {
        let path = state.path.clone();
        let index = state.view;
        let saved = state.position.clone();
        let remembered = state.view_name.clone();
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
            raw_scroll: ScrollHandle::default(),
            choice_geometry: Default::default(),
            scroll: ScrollHandle::default(),
            offset: 0,
            found: None,
            folds: Default::default(),
            interrupted_range: false,
            history_focus: None,
            paste: None,
            summary: None,
            selection: None,
            link_page: None,
            cards: Default::default(),
            images: Arc::default(),
            generation,
            tree: Arc::downgrade(&vault),
            checking: false,
            external: None,
        };
        let task = cx.background_executor().spawn(async move {
            let mut selected = index;
            let cancelled = || token.strong_count() == 0;
            let mut data = if name.is_none() && remembered.is_some() {
                vault.refresh_base(&path, index, remembered.as_deref(), cancelled)
            } else {
                vault.base_selected(&path, index, name.as_deref(), cancelled)
            }
            .map(|(i, doc)| {
                selected = i;
                doc
            });
            let fallback = name.is_none() && remembered.is_some()
                && data.as_ref().is_ok_and(|doc| doc.saved_view_name() != remembered.as_deref());
            let restored = data
                .as_mut()
                .ok()
                .and_then(|doc| doc.restore_position(saved));
            let interrupted = vault.pending_base_range().unwrap_or(true);
            (token, data, restored, selected, interrupted, fallback)
        });
        cx.spawn(async move |this, cx| {
            let (token, data, restored, selected, interrupted, fallback) = task.await;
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
                    v.interrupted_range = interrupted;
                    v.index = selected;
                    if let Some(pos) = restored {
                        if let Ok(doc) = &data {
                            v.folds = folds::Folds::restore(doc, pos.folds.as_ref());
                        }
                        v.sort = pos.sort;
                        v.offset = usize::from(pos.page) * PAGE;
                        let [x, y] = pos.scroll.map(|n| px(-f32::from(n)));
                        v.scroll.set_offset(point(x, y));
                    }
                    v.data = Some(data);
                    v.refresh_images();
                    if fallback {
                        s.status = s.appearance.language.text(
                            "Сохранённое имя представления не найдено или повторяется. Проверьте выбранную вкладку базы",
                            "Saved view name is missing or ambiguous. Check the selected base tab",
                        ).into();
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
        button.role(Role::Button).aria_label(label)
            .size(px(28.)).flex_none().flex().items_center().justify_center()
            .rounded_md().cursor_pointer().hover(move |d| d.bg(hover))
            .child(self.glyph(icon, 17.))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
    }

    fn base_panel(&self, view: &View, at: Option<(Host, usize)>, cx: &Context<Self>) -> Div {
        let token = || Arc::downgrade(&view.generation);
        let lang = self.appearance.language;
        if let Some(search) = self.inline_search_panel(view,at,cx) {return search}
        if let Some(panel)=&view.summary {return self.summary_panel(view,panel,cx)}
        if let Some(plan)=&view.paste {return self.paste_panel(view,plan,cx)}
        if let Some(panel) = self.cursor_edit_panel(view, at, cx) { return panel; }
        let mut area = div().flex().flex_col().size_full().min_w_0().p_2().gap_1();
        let path = view.path.clone();
        let tint = self.selected();
        let panel = self.panel();
        let line = if self.appearance.light {
            rgb(0xdcdbe1)
        } else {
            rgb(0x414048)
        };
        let current_kind = view.data.as_ref().and_then(|d| d.as_ref().ok())
            .and_then(|doc| doc.view_kind(view.index));
        let current_icon = view_style(current_kind, lang).0;
        let mut bar =
            div()
                .flex()
                .items_center()
                .flex_none().gap_1().min_w_0().flex_wrap()
                .child(self.glyph(current_icon, 17.))
                .child(div().id("base-title").flex_1().min_w_0().truncate()
                    .tooltip({
                        let path = path.clone();
                        move |w, cx| gpui_component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                    })
                    .child(if let Some(load) = &view.cell_load {
                        format!("{} · {}", lang.text("Чтение свойства · Esc для отмены", "Loading property · Esc to cancel"), load.path)
                    } else {
                        view.path.clone()
                    }));
        if let Some(loc) = at {
            let id = token();
            let index = view.index;
            let selected = view
                .data
                .as_ref()
                .and_then(|d| d.as_ref().ok())
                .map(|_| index);
            if selected.is_some() && self.v.is_base(&path) {
                let p = path.clone();
                bar = bar.child(
                    self.base_icon(div().id("inline-open"), Icon::Outgoing, lang.text("Открыть базу", "Open base"))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            match loc.0 {
                                Host::Pane(pane) if s.focus_base_host(pane, w, cx) => {
                                    s.show_base(p.clone(), Some(index), w, cx)
                                }
                                Host::Window(editor) => s.open_window_target(
                                    editor,
                                    p.clone(),
                                    WindowAction::Base(Some(index)),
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
                bar = bar.child(div().id("inline-first").cursor_pointer().text_sm().text_color(self.accent())
                    .child(lang.text("Открыть первое представление","Try first view"))
                    .on_click(cx.listener(move |s,_,_,cx| {
                        cx.stop_propagation();
                        if s.can_try_first(loc) { s.inline_reload(loc,&key,Some(0),cx); }
                    })));
            }
            if self.pin_candidate(loc).is_some() {
                let key = token();
                bar = bar.child(self.base_icon(div().id("inline-pin-view"),Icon::PinView,
                    lang.text("Заменить якорь в заметке на текущее представление","Set note link to current view"))
                    .on_click(cx.listener(move |s,_,w,cx| {
                        cx.stop_propagation();
                        if let Err(message) = s.edit_embed_anchor(loc,false,&key,w,cx) {
                            s.status = message;
                            cx.notify();
                        }
                    })));
            }
            if self.can_clear_anchor(loc) {
                let key = token();
                bar = bar.child(self.base_icon(div().id("inline-clear-anchor"),Icon::ClearQuery,
                    lang.text("Удалить якорь из заметки и открывать первое представление","Remove note anchor and use the first view"))
                    .on_click(cx.listener(move |s,_,w,cx| {
                        cx.stop_propagation();
                        if let Err(message) = s.edit_embed_anchor(loc,true,&key,w,cx) {
                            s.status = message;
                            cx.notify();
                        }
                    })));
            }
            bar = bar.child(
                self.base_icon(div().id("inline-refresh"), Icon::Refresh, lang.text("Обновить", "Refresh"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        s.inline_reload(loc, &id, selected, cx)
                    })),
            );
        } else {
            let button = self.base_icon(div().id("base-refresh"), Icon::Refresh, lang.text("Обновить", "Refresh"));
            #[cfg(all(test, windows))]
            let button = smoke::toolbar_point(button, 145000);
            let id = token();
            bar = bar.child(button.on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                if s.refresh_base_view(&id, cx).is_err() {
                    s.status = lang.text("Завершите правку или дождитесь обновления базы", "Finish editing or wait for the base refresh").into();
                    cx.notify();
                }
            })));
        }
        if view.interrupted_range {
            area = area.child(self.range_recovery_banner(at,view,cx));
        }
        let Some(data) = &view.data else {
            return area.child(bar).child(lang.text("Чтение базы…", "Loading base…"));
        };
        let doc = match data {
            Err(e) => return area.child(bar).child(e.clone()),
            Ok(d) => d,
        };
        if !view.source && self.workspace.properties && !view.interrupted_range {
            bar = self.history_buttons(bar,view,at,doc,cx);
        }
        if let Some(loc) = at && !doc.views.is_empty() && !view.interrupted_range && view.mcp_idle() && !view.checking {
            let generation=token();
            bar=bar.child(self.base_icon(div().id("inline-base-views"),Icon::TabList,
                lang.text("Выбрать представление","Choose view"))
                .on_click(cx.listener(move |s,_,w,cx|{
                    cx.stop_propagation();
                    let _ = s.open_inline_search(loc,&generation,"",true,w,cx);
                })));
        }
        if at.is_none() && self.workspace.recovery_enabled && doc.file_revision().is_some() {
            bar = bar.child(self.base_tool(view, rename::Step::History, cx));
        }
        if doc.table.is_ok() {
            if at.is_none() {
                bar = bar.child(self.base_tool(view, rename::Step::Start, cx))
            } else if !view.source && !view.interrupted_range && view.mcp_idle() && !view.checking {
                let generation=token();
                bar=bar.child(self.base_icon(div().id("inline-base-find"),Icon::Search,lang.text("Найти в базе","Search in base"))
                    .on_click(cx.listener(move |s,_,w,cx|{
                        cx.stop_propagation();
                        if let Some(at)=at {let _ = s.open_inline_search(at,&generation,"",false,w,cx);}
                    })));
                let generation=token();
                bar=bar.child(self.base_icon(div().id("inline-base-settings"),Icon::Settings,lang.text("Настройки представления","View settings"))
                    .on_click(cx.listener(move |s,_,w,cx|{
                        cx.stop_propagation();
                        s.embedded_settings(at,&generation,None,w,cx);
                    })));
            }
            let id = token();
            bar = bar.child(
                self.base_icon(div().id("base-source"), if view.source { current_icon } else { Icon::CodeBlock },
                    if view.source { lang.text("Показать представление", "Show view") }
                    else { lang.text("Показать исходник", "Show source") })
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
        if !view.source && doc.table.as_ref().is_ok_and(|t| t.presentation == Presentation::Table && !t.rows.is_empty()) {
            bar = bar.child(self.range_bar(view, at, cx));
        }
        if !view.source && doc.table.as_ref().is_ok_and(|t| t.group_label.is_some() && !t.rows.is_empty()) {
            let collapse = !view.folds.any();
            let id = token();
            let version = view.folds.version;
            let (icon, label) = if collapse {
                (Icon::FoldFolders, lang.text("Свернуть все группы", "Collapse all groups"))
            } else {
                (Icon::UnfoldFolders, lang.text("Развернуть все группы", "Expand all groups"))
            };
            bar = bar.child(self.base_icon(div().id("base-fold-all"), icon, label)
                .on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    s.fold_base(at, &id, version, None, collapse, cx);
                })));
        }
        if doc.link_name().is_some() && self.v.is_base(&path) {
            let id = token();
            let index = view.index;
            bar = bar.child(self.base_icon(div().id("copy-base-view-link"), Icon::CopyViewLink,
                lang.text("Копировать ссылку на представление", "Copy link to view"))
                .on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    let vault = s.v.clone();
                    let markdown = s.workspace.links.markdown;
                    let Some(v) = s.panel_mut(at, &id) else { return };
                    if !id.ptr_eq(&Arc::downgrade(&v.generation)) || v.index != index || !v.mcp_idle() || v.checking {
                        return;
                    }
                    let Some(Ok(doc)) = v.data.as_ref() else { return };
                    s.status = match vault.clipboard_base_view(&v.path, doc, markdown) {
                        Ok(text) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            lang.text("Ссылка на представление скопирована", "View link copied").into()
                        }
                        Err(e) => e,
                    };
                    cx.notify();
                })));
        }
        {
            let id = token();
            let block = view.source || doc.table.is_err();
            let (button, icon, label) = if block {
                ("copy-base-block", Icon::CopyBlock, lang.text("Копировать базу как блок Markdown", "Copy base as Markdown block"))
            } else {
                ("copy-base-tsv", Icon::Table, lang.text("Копировать все строки, включая свёрнутые (TSV)", "Copy all rows including collapsed groups (TSV)"))
            };
            bar = bar.child(self.base_icon(div().id(button), icon, label)
                .on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    let vault = s.v.clone();
                    let Some(v) = s.panel_mut(at, &id) else { return };
                    if !id.ptr_eq(&Arc::downgrade(&v.generation)) || !v.mcp_idle() || v.checking {
                        return;
                    }
                    let Some(Ok(doc)) = v.data.as_ref() else { return };
                    if doc.file_revision().is_some_and(|r| vault.base_changed(&v.path, r)) {
                        s.status = lang.text("Обновите базу перед копированием", "Refresh the base before copying").into();
                    } else {
                        let result = if block {
                            vault::base_markdown(&doc.source)
                        } else {
                            doc.table.as_ref().map_err(Clone::clone)
                                .and_then(|table| table.clipboard_tsv().map_err(String::from))
                        };
                        s.status = match result {
                            Ok(text) => {
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                                if block {
                                    lang.text("Блок базы скопирован", "Base block copied").into()
                                } else {
                                    lang.text("Строки базы скопированы в TSV", "Base rows copied as TSV").into()
                                }
                            }
                            Err(e) => e,
                        };
                    }
                    cx.notify();
                })));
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
                let Some(tab) = scroll.bounds_for_item(selected) else { return };
                let row = scroll.bounds();
                let metrics = (selected, row.size.width, tab.left() - row.left(), tab.size.width);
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
            let (icon, kind) = view_style(doc.view_kind(i), lang);
            let number = repeated.contains(name.as_str()).then(||format!("#{}",i+1));
            let title = match &number {
                Some(n) => format!("{name} · {kind} · {n}"),
                None => format!("{name} · {kind}"),
            };
            let p = path.clone();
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
                    .role(Role::Button).aria_label(title.clone())
                    .px_2().h(px(28.)).max_w(px(220.)).flex().items_center()
                    .flex_none().rounded_md().cursor_pointer()
                    .when(i == view.index, |d| d.bg(tint))
                    .when(i != view.index, |d| d.text_color(self.muted_text()))
                    .hover(move |d| d.bg(tint))
                    .tooltip({
                        move |w, cx| gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                    })
                    .gap_1().child(self.glyph(icon, 14.))
                    .child(div().min_w_0().truncate().child(name.clone()))
                    .when_some(number, |d,n|d.child(div().flex_shrink_0().text_xs().child(n)))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(loc) = at {
                            cx.stop_propagation();
                            s.inline_reload(loc, &id, Some(i), cx)
                        } else {
                            s.show_base(p.clone(), Some(i), w, cx)
                        }
                    })),
            );
        }
        if at.is_none() && !doc.views.is_empty() {
            let mut strip = div()
                .flex()
                .flex_wrap().flex_none()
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
                area = area.child(format!("Представление недоступно · {e}"))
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
                    .font_family(crate::fonts::mono())
                    .whitespace_nowrap()
                    .child(doc.source.clone()),
            );
        }
        let table = doc.table.as_ref().unwrap();
        let total = table.rows.len();
        let (grid,card_width) = view.card_grid(div(),table,cx);
        let mut grid = grid
            .id(("base-grid", view.offset))
            .track_scroll(&view.scroll)
            .flex_1()
            .min_h_0()
            .overflow_scroll();
        if let Some(selection) = &view.selection {
            grid = self.range_keys(grid, view, at, selection, cx);
        }
        let mut widths = table.widths.clone();
        if let Some(drag) = &view.resize
            && let Some(width) = widths.get_mut(drag.column)
        {
            *width = f32::from(drag.current);
        }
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
                .bg(panel)
                .text_sm()
                .children(cells.iter().enumerate().map(|(i, value)| {
                    let label = summary_text(value,lang);
                    let tip = if label.is_empty() {
                        format!("{} · {}",lang.text("Добавить сводку","Add summary"),table.headers[i])
                    } else {
                        format!("{} · {label}", table.headers[i])
                    };
                    cell(i, &label)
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
        if table.presentation == Presentation::Table {
            grid = grid.child(row().bg(panel).font_weight(FontWeight::SEMIBOLD).children(
                table.headers.iter().enumerate().map(|(i, h)| {
                    let id = token();
                    let arrow = match view.sort {
                        Some((k, false)) if k == i => " ↑",
                        Some((k, true)) if k == i => " ↓",
                        _ => "",
                    };
                    let title = match &view.resize {
                        Some(drag) if drag.column == i => format!("{} px · {h}", drag.current),
                        _ => format!("{h}{arrow}"),
                    };
                    let header = cell(i, &title)
                        .id(("base-column", i))
                        .map(|d| {
                            let generation = token();
                            d.tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(
                                    if at.is_some() {lang.text("Щелчок — сортировка · Правая кнопка — настройки столбцов","Click to sort · Right-click for column settings")} else {lang.text("Щелчок — сортировка · Правая кнопка — сводка","Click to sort · Right-click to summarize")},
                                )
                                .build(w, cx)
                            })
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |s, _, w, cx| {
                                    cx.stop_propagation();
                                    s.choose_column_summary(at, &generation, i, w, cx);
                                }),
                            )
                        })
                        .when(i == 0, |d| {
                            #[cfg(all(test, windows))]
                            let d = smoke::toolbar_point(d, 188520);
                            d
                        })
                        .cursor_pointer()
                        .hover(move |d| d.bg(tint))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if at.is_some() {
                                cx.stop_propagation()
                            }
                            if let Some(v) = s.panel_mut(at, &id)
                                && v.set_order(match v.sort {
                                    Some((c, true)) if c == i => None,
                                    Some((c, false)) if c == i => Some((i, true)),
                                    _ => Some((i, false)),
                                })
                            {
                                cx.notify()
                            }
                        }));
                    div()
                        .relative()
                        .flex_none()
                        .child(header)
                        .child(self.width_handle(view, at, i, cx))
                }),
            ));
        }
        let mut hidden = false;
        for (i, item) in table.rows.iter().enumerate().skip(view.offset).take(PAGE) {
            if let Some(group) = item.group.as_deref()
                && (i == view.offset || !table.rows[i - 1].same_group(item))
            {
                let label = table.group_label.as_deref().unwrap_or_default();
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
                let title = format!("{label}  ·  {value}");
                let tip = format!("{} · {title} ({})", if hidden {
                    lang.text("Развернуть группу", "Expand group")
                } else {
                    lang.text("Свернуть группу", "Collapse group")
                }, range.len());
                let hover = self.chrome_hover();
                grid = grid.child(
                    div().id(("base-group", i))
                        .role(Role::Button).aria_label(tip.clone())
                        .flex().items_center().gap_2().cursor_pointer()
                        .bg(tint).hover(move |d| d.bg(hover))
                        .px_2().py_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .w_full().flex_none()
                        .child(self.glyph(if hidden { Icon::ChevronRight } else { Icon::ChevronDown }, 15.))
                        .child(div().min_w_0().truncate().child(title))
                        .child(div().flex_none().text_sm().text_color(self.muted_text()).child(range.len().to_string()))
                        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            s.fold_base(at, &id, version, Some(i), collapse, cx);
                        })),
                );
                if !hidden && let Some((start, values)) = table.summaries.range(..=i).next_back()
                    && table.rows[*start].same_group(item)
                {
                    grid = grid.child(summary(*start, values));
                }
            }
            if hidden { continue; }
            let path = item.path.clone();
            let open =
                self.v.contains_note(&path) || self.v.is_board(&path) || self.v.is_base(&path);
            let tip = if at.is_none()
                && self.workspace.properties
                && self.v.contains_note(&path)
                && (0..table.headers.len()).any(|col| table.note_key(col).is_some())
            {
                format!("{path} · {}",lang.text("ПКМ по свойству для изменения","Right-click a property to edit"))
            } else {
                path.clone()
            };
            let linked = |column: usize, field: Div| {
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
                Presentation::Table => row().children(
                    item.cells
                        .iter()
                        .enumerate()
                        .map(|(column, value)| linked(column, cell(column, value))),
                ),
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
                        if let Cover::Image(image) = cover {
                            frame = frame.relative().child(self.cover_button(view,at,i,&item.path,image,cx));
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
                    .when(view.found.as_ref() == Some(&item.path), |d| {
                        d.bg(tint).border_1().border_color(self.accent())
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
                        d.cursor_pointer().on_click(cx.listener(move |s, _, w, cx| {
                            if let Some((pane, _)) = at {
                                cx.stop_propagation();
                                match pane {
                                    Host::Window(editor) => {
                                        s.open_window_target(
                                            editor,
                                            path.clone(),
                                            WindowAction::Base(None),
                                            w,
                                            cx,
                                        );
                                        return;
                                    }
                                    Host::Pane(pane) if !s.focus_base_host(pane, w, cx) => return,
                                    _ => {}
                                }
                            }
                            s.action(Cmd::Open(path.clone()), w, cx)
                        }))
                    }),
            );
        }
        if table.group_label.is_none()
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
            .when(view.folds.any(), |d| d.child(
                div().text_sm().text_color(self.muted_text())
                    .child(format!("{} · {}", lang.text("Скрыто", "Hidden"), view.folds.hidden_rows))
            ));
        if total > PAGE {
            footer = footer.child(div().text_sm().text_color(self.muted_text())
                .child(format!("{} {}/{}",lang.text("Страница","Page"), view.offset/PAGE+1, total.div_ceil(PAGE))));
        }
        if table.incomplete_yaml > 0 {
            footer = footer.child(format!("{} · {}", lang.text("Не прочитан YAML", "Unread YAML"), table.incomplete_yaml))
        }
        if table.incomplete_backlinks > 0 {
            footer = footer.child(format!(
                "{} · {}",
                lang.text("Обратные ссылки неполны · не прочитано источников", "Incomplete backlinks · unread sources"),
                table.incomplete_backlinks
            ))
        }
        if table.skipped > 0 {
            footer = footer.child(format!("{} · {}", lang.text("Пропущено файлов", "Skipped files"), table.skipped))
        }
        for (i, label) in [lang.text("← Назад", "← Previous"), lang.text("Далее →", "Next →")].into_iter().enumerate() {
            if (i == 0 && view.offset > 0) || (i == 1 && view.offset + PAGE < total) {
                let button =
                    div()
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
                footer = footer.child(self.range_page_button(view,at,i==1,button,cx));
            }
        }
        area = area.child(grid);
        if let Some((index, column, start)) = view.link_page
            && let Some(row) = table.rows.get(index)
            && let Some(links) = row.link_cells.get(&column)
            && !links.is_empty()
        {
            area = area.child(self.base_link_panel(
                view,
                at,
                (index, column, start),
                &table.headers[column],
                links,
                cx,
            ));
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
            Cover::Unavailable => frame.text_sm().child(self.appearance.language.text("Нет локальной обложки","No local cover")),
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
                            .unwrap_or(self.appearance.language.text("Загрузка…","Loading…"))
                            .to_owned(),
                    )
                }
            }
        }
    }
}
