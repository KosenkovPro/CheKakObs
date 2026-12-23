use super::*;
mod create;
mod embedded;
mod refresh;
pub(super) use create::InsertTarget;
mod rename;
pub(crate) use embedded::InlineBases;
use vault::bases::{Cover, Document, Marker, Presentation};

use vault::bases::PAGE_SIZE as PAGE;
pub(super) struct View {
    pub path: String,
    pub index: usize,
    pub data: Option<vault::Result<Document>>,
    source: bool,
    edit: Option<rename::Edit>,
    sort: Option<(usize, bool)>,
    offset: usize,
    pub scroll: ScrollHandle,
    pub choices: ScrollHandle,
    pub images: Arc<Vec<String>>,
    generation: Arc<()>,
    tree: std::sync::Weak<Vault>,
    checking: bool,
}
impl View {
    fn capture(&self, state: &mut vault::BaseState) {
        if state.view != self.index {
            state.view = self.index;
            state.position = None
        }
        if let Some(Ok(doc)) = &self.data
            && doc.table.is_ok()
        {
            let p = self.scroll.offset();
            state.position = doc.position(
                self.sort,
                self.offset,
                [p.x, p.y].map(|v| (-f32::from(v)).round() as u16),
            );
        }
    }
    fn refresh_images(&mut self) {
        let mut paths = Vec::new();
        if let Some(Ok(doc)) = &self.data
            && let Ok(table) = &doc.table
        {
            for item in table.rows.iter().skip(self.offset).take(PAGE) {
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
        if self.file_host.is_some() {
            w.remove_window();
            return;
        }
        if self.close_shared(w, cx) {
            return;
        }
        self.close_linked_file(cx);
        if let Some(v) = self.base.take() {
            if let Some(mut state) = self.bases.iter().find(|b| b.path == v.path).cloned() {
                v.capture(&mut state);
                self.remember_closed(reopen::Closed::Base(state));
            }
            self.file_slots.retain(|(p, _)| p != &v.path);
            self.bases.retain(|b| b.path != v.path)
        }
        if self.after_file_close(w, cx) {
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
    fn open_base_selection(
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
            if let Some(index) = selected
                && index != b.view
            {
                b.view = index;
                b.position = None;
            }
            b.clone()
        } else {
            let state = vault::BaseState {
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
        let generation = Arc::new(());
        let token = Arc::downgrade(&generation);
        let view = View {
            path: path.clone(),
            index,
            data: None,
            source: false,
            edit: None,
            sort: None,
            choices: ScrollHandle::default(),
            scroll: ScrollHandle::default(),
            offset: 0,
            images: Arc::default(),
            generation,
            tree: Arc::downgrade(&vault),
            checking: false,
        };
        let task = cx.background_executor().spawn(async move {
            let mut selected = index;
            let mut data = vault
                .base_selected(&path, index, name.as_deref(), || token.strong_count() == 0)
                .map(|(i, doc)| {
                    selected = i;
                    doc
                });
            let restored = data
                .as_mut()
                .ok()
                .and_then(|doc| doc.restore_position(saved));
            (token, data, restored, selected)
        });
        cx.spawn(async move |this, cx| {
            let (token, data, restored, selected) = task.await;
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
                    v.index = selected;
                    if let Some(pos) = restored {
                        v.sort = pos.sort;
                        v.offset = usize::from(pos.page) * PAGE;
                        let [x, y] = pos.scroll.map(|n| px(-f32::from(n)));
                        v.scroll.set_offset(point(x, y));
                    }
                    v.data = Some(data);
                    v.refresh_images();
                    cx.notify()
                }
            });
        })
        .detach();
        view
    }
    pub(super) fn base_view(&self, view: &View, cx: &Context<Self>) -> Div {
        self.base_panel(view, None, cx)
    }
    fn base_panel(&self, view: &View, at: Option<(PaneTarget, usize)>, cx: &Context<Self>) -> Div {
        let token = || Arc::downgrade(&view.generation);
        let mut area = div().flex().flex_col().size_full().p_3().gap_2();
        let path = view.path.clone();
        let tint = self.selected();
        let panel = self.panel();
        let line = if self.appearance.light {
            rgb(0xdcdbe1)
        } else {
            rgb(0x414048)
        };
        let mut bar = div().flex().items_center().gap_2().child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(format!("▤   {}", view.path)),
        );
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
                    div()
                        .id("inline-open")
                        .cursor_pointer()
                        .px_2()
                        .hover(move |d| d.bg(tint))
                        .child("Открыть")
                        .on_click(cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            if s.focus_base_host(loc.0, w, cx) {
                                s.show_base(p.clone(), Some(index), w, cx)
                            }
                        })),
                );
            }
            bar = bar.child(
                div()
                    .id("inline-refresh")
                    .cursor_pointer()
                    .px_2()
                    .hover(move |d| d.bg(tint))
                    .child("Обновить")
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        s.inline_reload(loc, &id, selected, cx)
                    })),
            );
        } else {
            bar = bar.child(self.btn(145000, "Обновить".into(), Cmd::Open(path.clone()), cx));
        }
        let Some(data) = &view.data else {
            return area.child(bar).child("Чтение базы…");
        };
        let doc = match data {
            Err(e) => return area.child(bar).child(e.clone()),
            Ok(d) => d,
        };
        if doc.table.is_ok() {
            if at.is_none() {
                bar = bar.child(self.rename_button(view, rename::Step::Start, cx))
            }
            let id = token();
            bar = bar.child(
                div()
                    .id("base-source")
                    .rounded_md()
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .hover(move |d| d.bg(tint))
                    .child(if view.source {
                        "Представление"
                    } else {
                        "Исходник"
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if at.is_some() {
                            cx.stop_propagation()
                        }
                        if let Some(v) = s.panel_mut(at, &id) {
                            v.source = !v.source;
                            cx.notify()
                        }
                    })),
            );
        }
        area = area.child(bar);
        let mut choices = div()
            .id("base-views")
            .track_scroll(&view.choices)
            .flex()
            .flex_none()
            .overflow_x_scroll()
            .gap_1();
        for (i, name) in doc.views.iter().enumerate() {
            let p = path.clone();
            let id = token();
            choices = choices.child(
                div()
                    .id(("base-view", i))
                    .when(at == Some((PaneTarget::Active, 0)), |d| {
                        #[cfg(all(test, windows))]
                        let d = smoke::toolbar_point(d, 189200 + i);
                        d
                    })
                    .px_3()
                    .py_2()
                    .flex_none()
                    .rounded_md()
                    .cursor_pointer()
                    .when(i == view.index, |d| d.bg(tint))
                    .hover(move |d| d.bg(tint))
                    .child(name.clone())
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
        area = area.child(choices);
        if view.source || doc.table.is_err() {
            if let Err(e) = &doc.table {
                area = area.child(format!("Представление недоступно · {e}"))
            }
            return area.child(
                div()
                    .id("base-raw")
                    .flex_1()
                    .min_h_0()
                    .overflow_scroll()
                    .p_3()
                    .bg(panel)
                    .font_family("Consolas")
                    .whitespace_nowrap()
                    .child(doc.source.clone()),
            );
        }
        let table = doc.table.as_ref().unwrap();
        let total = table.rows.len();
        let mut grid = div()
            .id(("base-grid", view.offset))
            .track_scroll(&view.scroll)
            .flex_1()
            .min_h_0()
            .overflow_scroll();
        let cell = |text: &str| {
            div()
                .w(px(196.))
                .flex_none()
                .border_r_1()
                .border_color(line)
                .px_3()
                .py_2()
                .truncate()
                .child(text.to_owned())
        };
        let row = || {
            div()
                .flex()
                .w(px(196. * table.headers.len() as f32))
                .border_b_1()
                .border_color(line)
        };
        let summary = |cells: &Vec<String>| {
            row()
                .bg(panel)
                .text_sm()
                .children(cells.iter().map(|value| cell(value)))
        };
        let cards = matches!(table.presentation, Presentation::Cards { .. });
        if cards {
            grid = grid
                .flex()
                .flex_wrap()
                .content_start()
                .items_start()
                .gap_3()
        }
        if table.presentation == Presentation::Table {
            grid = grid.child(row().bg(panel).font_weight(FontWeight::SEMIBOLD).children(
                table.headers.iter().enumerate().map(|(i, h)| {
                    let id = token();
                    let arrow = match view.sort {
                        Some((k, false)) if k == i => " ↑",
                        Some((k, true)) if k == i => " ↓",
                        _ => "",
                    };
                    cell(&format!("{h}{arrow}"))
                        .id(("base-column", i))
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
                                && let Some(Ok(doc)) = &mut v.data
                                && let Ok(t) = &mut doc.table
                                && i < t.headers.len()
                            {
                                let desc = v.sort == Some((i, false));
                                t.sort(Some(i), desc);
                                v.sort = Some((i, desc));
                                v.offset = 0;
                                v.refresh_images();
                                v.scroll = ScrollHandle::default();
                                cx.notify()
                            }
                        }))
                }),
            ));
        }
        for (i, item) in table.rows.iter().enumerate().skip(view.offset).take(PAGE) {
            if let Some(group) = item.group.as_deref()
                && (i == view.offset || !table.rows[i - 1].same_group(item))
            {
                let label = table.group_label.as_deref().unwrap_or_default();
                let value = if group.is_empty() {
                    "Без значения"
                } else {
                    group
                };
                grid = grid.child(
                    div()
                        .bg(tint)
                        .px_3()
                        .py_2()
                        .font_weight(FontWeight::SEMIBOLD)
                        .w_full()
                        .flex_none()
                        .child(format!("{label}  ·  {value}")),
                );
                if let Some((start, values)) = table.summaries.range(..=i).next_back()
                    && table.rows[*start].same_group(item)
                {
                    grid = grid.child(summary(values));
                }
            }
            let path = item.path.clone();
            let open =
                self.v.contains_note(&path) || self.v.is_board(&path) || self.v.is_base(&path);
            let tip = path.clone();
            let entry = match &table.presentation {
                Presentation::Table => row().children(item.cells.iter().map(|value| cell(value))),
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
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{prefix}{}", item.cells[0])),
                        );
                        for value in item.cells.iter().skip(1).filter(|v| !v.is_empty()) {
                            lines = lines.child(div().pl_6().py_1().child(value.clone()))
                        }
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
                        .w(px(*width))
                        .max_w_full()
                        .flex_none()
                        .bg(panel)
                        .border_1()
                        .border_color(line)
                        .rounded_lg()
                        .overflow_hidden();
                    if let Some(cover) = &item.cover {
                        let frame = div()
                            .w_full()
                            .aspect_ratio(*aspect)
                            .bg(tint)
                            .flex()
                            .items_center()
                            .justify_center();
                        card = card.child(match cover {
                            Cover::Color(c) => frame.bg(rgb(*c)),
                            Cover::Unavailable => frame.text_sm().child("Нет локальной обложки"),
                            Cover::Image(path) => {
                                if let Some((data, _)) = self.pictures.board_image(path) {
                                    frame.child(img(data).size_full().object_fit(if *contain {
                                        ObjectFit::Contain
                                    } else {
                                        ObjectFit::Cover
                                    }))
                                } else {
                                    frame.p_2().text_sm().child(
                                        self.pictures
                                            .board_error(path)
                                            .unwrap_or("Загрузка…")
                                            .to_owned(),
                                    )
                                }
                            }
                        });
                    }
                    let mut fields = div().p_3().flex().flex_col().gap_2();
                    for (n, (name, value)) in table.headers.iter().zip(&item.cells).enumerate() {
                        if n == 0 {
                            fields = fields.child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(value.clone()),
                            )
                        } else if !value.is_empty() {
                            fields = fields.child(
                                div()
                                    .text_sm()
                                    .child(div().opacity(0.65).truncate().child(name.clone()))
                                    .child(div().truncate().child(value.clone())),
                            )
                        }
                    }
                    card.child(fields)
                }
            };
            grid = grid.child(
                entry
                    .id(("base-row", i))
                    .when(at == Some((PaneTarget::Active, 0)) && i == 1, |d| {
                        #[cfg(all(test, windows))]
                        let d = smoke::toolbar_point(d, 189339);
                        d
                    })
                    .hover(move |d| d.bg(tint))
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .when(open, |d| {
                        d.cursor_pointer().on_click(cx.listener(move |s, _, w, cx| {
                            if let Some((pane, _)) = at {
                                cx.stop_propagation();
                                if !s.focus_base_host(pane, w, cx) {
                                    return;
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
            grid = grid.child(summary(s));
        }
        let mut footer = div()
            .flex()
            .items_center()
            .gap_3()
            .child(format!("Строк · {total}"));
        if table.skipped > 0 {
            footer = footer.child(format!("Пропущено файлов · {}", table.skipped))
        }
        for (i, label) in ["← Назад", "Далее →"].into_iter().enumerate() {
            if (i == 0 && view.offset > 0) || (i == 1 && view.offset + PAGE < total) {
                let offset = if i == 0 {
                    view.offset.saturating_sub(PAGE)
                } else {
                    view.offset + PAGE
                };
                let id = token();
                footer = footer.child(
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
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if at.is_some() {
                                cx.stop_propagation()
                            }
                            if let Some(v) = s.panel_mut(at, &id) {
                                v.offset = offset;
                                v.refresh_images();
                                v.scroll = ScrollHandle::default();
                                cx.notify()
                            }
                        })),
                )
            }
        }
        area.child(grid).child(footer)
    }
}
