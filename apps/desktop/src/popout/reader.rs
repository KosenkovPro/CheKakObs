use super::*;
mod background;
use reading::find::Host;
impl Host for Popout {
    fn reveal_match(
        &mut self,
        owner: EntityId,
        generation: &std::sync::Weak<vault::ReadingSources>,
        index: usize,
    ) -> bool {
        if self.id != Some(owner) || self.blank.active.is_some() {
            return false;
        }
        let Some(r) = self.readers.get_mut(&owner) else {
            return false;
        };
        if !generation.ptr_eq(&Arc::downgrade(&r.sources)) || index >= r.rows.len() {
            return false;
        }
        Desk::reveal_reading_row(&mut r.rows, index);
        true
    }
    fn find_slot(&mut self) -> &mut Option<reading::find::Find> {
        &mut self.reader_find
    }
}
impl Popout {
    pub(super) fn start_reader_find(
        &mut self,
        id: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(r) = self.readers.get(&id) {
            self.start_find(id, r.scroll.clone(), r.focus.clone(), w, cx);
        }
    }
}
mod pdfs;
use gpui_component::input::Rope;
use ropey::{LineType, extra::esoterica::ropes_are_instances};

pub(super) struct Reader {
    pub(super) rows: Vec<vault::ReadingLine>,
    source: Rope,
    pub(super) path: String,
    pub(super) revision: String,
    pub(super) images: Vec<String>,
    pub(super) sources: Arc<vault::ReadingSources>,
    tree: std::sync::Weak<Vault>,
    map: Option<std::rc::Rc<reading::viewport::Page>>,
    pending: Option<Arc<()>>,
    queued: bool,
    pub(super) loading: bool,
    pub(super) after_task: Option<(Option<bool>, vault::Task)>,
    pub(super) error: Option<String>,
    pub(super) figures: Vec<vault::Figure>,
    pub(super) history: reading::TaskTrail,
    pub(super) section: Option<outline::Restore>,
    pdf_indices: Vec<usize>,
    pub(super) pdf_pages: std::collections::BTreeMap<usize, vault::PdfTarget>,
    pub(super) scroll: reading::Viewport,
    restore: Option<vault::View>,
    focus: FocusHandle,
    pub(super) cursor: usize,
}

impl Reader {
    pub(super) fn current_for(&self, t: &Tab, cx: &App) -> bool {
        self.path == t.n.path
            && !self.loading
            && self.error.is_none()
            && self.after_task.is_none()
            && ropes_are_instances(&self.source, t.e.read(cx).committed_text())
    }

    pub(super) fn at_position(&self, byte: usize) -> bool {
        let (top, dy) = self.scroll.logical_scroll_top();
        dy == px(0.)
            && byte <= self.source.len()
            && self.source.is_char_boundary(byte)
            && self.rows.get(top).is_some_and(|l| {
                l.depth == 0
                    && l.covers_row(self.source.byte_to_line_idx(byte, LineType::LF) as u32)
            })
    }
    pub(super) fn follow_selection(&mut self) {
        self.restore = None;
        // A second jump to the same marker still has to scroll back to it.
        self.cursor = usize::MAX;
    }
    pub(super) fn restore_visit(&mut self, view: &vault::View, cursor: usize) {
        self.cursor = cursor;
        if self.revision == view.revision && self.path == view.path {
            self.restore = None;
            self.scroll.restore(view, &self.source);
        } else {
            self.restore = Some(view.clone());
        }
    }

    fn jump(&mut self, row: usize) {
        let index = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, l)| l.depth == 0 && l.source_row as usize <= row)
            .map(|(i, _)| i)
            .next_back()
            .unwrap_or(0);
        if index < self.rows.len() {
            Desk::reveal_reading_row(&mut self.rows, index);
            self.scroll.scroll_to_top_of_item(index);
        }
    }
    fn reveal(&mut self, byte: usize) {
        self.cursor = byte.min(self.source.len());
        self.jump(self.source.byte_to_line_idx(self.cursor, LineType::LF));
    }
}

impl Popout {
    pub(super) fn toggle_reader(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.id else { return };
        if self.readers.remove(&id).is_some() {
            self.resume_editor = true;
            self.format_error = None;
        } else {
            self.refresh_reader(w, cx);
        }
        cx.notify();
    }
    pub(super) fn refresh_reader(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        let d = desk.read(cx);
        let Some(t) = d.window_tab(h) else { return };
        let id = t.e.entity_id();
        let e = t.e.read(cx);
        if e.is_composing() || t.opening || self.id != Some(id) {
            return;
        }
        if !self.readers.contains_key(&id) {
            self.card_history = None;
            let focus = cx.focus_handle();
            self.readers.insert(
                id,
                Reader {
                    rows: vec![],
                    source: e.committed_text().clone(),
                    path: t.n.path.clone(),
                    revision: String::new(),
                    images: vec![],
                    sources: Arc::default(),
                    figures: vec![],
                    history: Default::default(),
                    section: None,
                    after_task: None,
                    pdf_indices: vec![],
                    pdf_pages: Default::default(),
                    scroll: Default::default(),
                    restore: None,
                    focus,
                    cursor: e.selected_range().start,
                    tree: Default::default(),
                    map: None,
                    pending: None,
                    queued: false,
                    loading: false,
                    error: None,
                },
            );
            self.readers[&id].focus.focus(w, cx);
            self.clear_preview(w, cx);
        }
        self.format_error = None;
        self.request_page(h, true, cx);
        cx.notify();
    }
    pub(super) fn sync_reader(
        &mut self,
        parent: &Entity<Desk>,
        h: AnyWindowHandle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = parent.read(cx).window_tab(h) else {
            return;
        };
        let id = t.e.entity_id();
        let Some(reader) = self.readers.get_mut(&id) else {
            return;
        };
        let e = t.e.read(cx);
        if reader.pending.is_none()
            && reader.error.is_none()
            && (reader.queued
                || reader.sources.strict_line_breaks != parent.read(cx).workspace.strict_line_breaks
                || reader.path != t.n.path
                || !ropes_are_instances(&reader.source, e.committed_text())
                || !reader.tree.ptr_eq(&Arc::downgrade(&parent.read(cx).v)))
        {
            self.request_page(h, true, cx);
            return;
        }
        let cursor = e.selected_range().start;
        if reader.cursor != cursor && ropes_are_instances(&reader.source, e.committed_text()) {
            reader.reveal(cursor);
        }
        if self.palette.is_none() && self.link_choice.is_none() && e.focus_handle(cx).is_focused(w)
        {
            reader.focus.focus(w, cx);
        }
    }
    pub(super) fn reader_scroll(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(reader) = self.id.and_then(|id| self.readers.get(&id)) else {
            return false;
        };
        if reader.focus.is_focused(w)
            && let Some(key) = hotkeys::chord(&e.keystroke)
            && matches!(key.as_str(), "Ctrl+Z" | "Ctrl+Y" | "Ctrl+Shift+Z")
        {
            let redo = key != "Ctrl+Z";
            if !e.is_held
                && let Some(id) = self.id
            {
                self.history_press.claim(&e.keystroke);
                if reader.loading || reader.after_task.is_some() || reader.error.is_some() {
                    cx.stop_propagation();
                    w.prevent_default();
                    return true;
                }
                if let Some(task) = reader.history.next(id, redo).cloned() {
                    self.reader_task(id, task, Some(redo), w, cx);
                } else if reader
                    .section
                    .as_ref()
                    .is_some_and(|step| step.redo == redo)
                {
                    self.replay_window_section(id, redo, w, cx);
                }
            }
            cx.stop_propagation();
            w.prevent_default();
            return true;
        }
        let m = e.keystroke.modifiers;
        if !reader.focus.is_focused(w) || m.control || m.alt || m.platform {
            return false;
        }
        let scroll = &reader.scroll;
        let y = scroll.offset().y;
        let page = (scroll.bounds().size.height - px(32.)).max(px(32.));
        let min = -scroll.max_offset().y;
        let next = match e.keystroke.key.as_str() {
            "home" => px(0.),
            "end" => min,
            "up" => y + px(32.),
            "down" => y - px(32.),
            "pageup" => y + page,
            "space" if m.shift => y + page,
            "pagedown" | "space" => y - page,
            _ => return false,
        };
        scroll.set_offset(point(px(0.), next.clamp(min, px(0.))));
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
        true
    }
    pub(super) fn reader_view(
        &self,
        d: &Desk,
        id: EntityId,
        mut panels: std::collections::BTreeMap<usize, Div>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let r = &self.readers[&id];
        let mut page = r
            .scroll
            .attach(div(), &r.map)
            .id(("window-read", id))
            .track_focus(&r.focus)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&r.scroll);
        if r.rows.is_empty() && r.revision.is_empty() {
            return page
                .child(
                    r.error
                        .clone()
                        .unwrap_or_else(|| "Подготовка страницы…".into()),
                )
                .into_any_element();
        }
        let find = self.reader_find.as_ref().filter(|f| f.owner == id);
        if let Some(f) = find {
            f.begin();
        }
        let mut block_tail = false;
        let mut hidden = vec![false; r.rows.len()];
        let mut folded_until = 0;
        for (i, line) in r.rows.iter().enumerate() {
            if let Some(parent) = line.parent_callout {
                hidden[i] = hidden[parent]
                    || r.rows[parent]
                        .callout
                        .as_ref()
                        .is_some_and(|c| c.fold == Some(true));
            }
            if hidden[i] || i < folded_until {
                hidden[i] = true;
                let panel = (d.workspace.bases && line.base.is_some()) || panels.contains_key(&i);
                let mut skip = panel;
                if let Some(code) = &line.code {
                    if let Some(header) = &code.header {
                        skip |= header
                            .diagram
                            .as_ref()
                            .is_some_and(|key| d.figures.ready(key));
                    } else {
                        skip |= block_tail;
                    }
                    block_tail = skip && !code.last;
                } else {
                    block_tail = false;
                }
                if !skip
                    && !r.pdf_pages.contains_key(&i)
                    && let Some(f) = find
                {
                    f.hidden_row(i, line, d, true);
                }
                page = page.child(div().h(px(0.)));
                continue;
            }
            if line.layout.folded
                && let Some(end) = line.layout.fold_end
            {
                folded_until = end;
            }
            if (d.workspace.bases && line.base.is_some()) || panels.contains_key(&i) {
                block_tail = line.code.as_ref().is_some_and(|c| !c.last);
                let panel = panels.remove(&i).unwrap_or_else(|| {
                    div()
                        .p_2()
                        .child("Достигнут лимит встроенных баз на странице")
                });
                let mut container = div().py_2();
                if let Some(header) = line.code.as_ref().and_then(|code| code.header.as_ref())
                    && header.language == "query"
                {
                    let term = header
                        .contents
                        .trim()
                        .chars()
                        .take(100)
                        .collect::<String>()
                        .replace(['\n', '\r'], " ");
                    container = container.px_3().bg(d.panel()).rounded_md().child(
                        div()
                            .text_sm()
                            .text_color(d.accent())
                            .truncate()
                            .child(format!("Поиск · {term}")),
                    );
                }
                page = page.child(container.child(panel));
                continue;
            }
            if let Some(code) = &line.code {
                if let Some(header) = &code.header {
                    block_tail = false;
                    if let Some(rendered) =
                        header.diagram.as_ref().and_then(|key| d.figures.view(key))
                    {
                        block_tail = !code.last;
                        page = page.child(div().py_2().child(rendered));
                        continue;
                    }
                } else if block_tail {
                    block_tail = !code.last;
                    page = page.child(div().h(px(0.)));
                    continue;
                }
            } else {
                block_tail = false;
            }
            let indent =
                (line.depth + line.layout.list_depth.saturating_sub(1) + line.layout.quotes)
                    .min(16);
            let mut row = div()
                .id(("reader-row", i))
                .ml(px(indent as f32 * 16.))
                .min_h(px(21.))
                .px_2()
                .py_1()
                .when(
                    line.depth > 0 || line.layout.quotes > 0 || line.parent_callout.is_some(),
                    |b| b.border_l_2().border_color(d.selected()),
                )
                .when(line.heading, |b| {
                    b.mt_3()
                        .text_size(px(reading::lists::heading_size(line.heading_level)))
                        .text_color(d.accent())
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(line.code.is_some(), |b| {
                    b.bg(d.panel()).font_family(crate::fonts::mono()).py_0()
                });
            if line.layout.fold_end.is_some() {
                let displayed = Arc::downgrade(&r.sources);
                row = row.flex().items_start().child(
                    div()
                        .id(("reader-block-fold", i))
                        .w(px(17.))
                        .flex_none()
                        .role(Role::Button)
                        .aria_label(if line.layout.folded {
                            "Развернуть блок"
                        } else {
                            "Свернуть блок"
                        })
                        .cursor_pointer()
                        .rounded_sm()
                        .hover(|d| d.bg(rgba(0x88888830)))
                        .child(if line.layout.folded { "▸" } else { "▾" })
                        .on_click(cx.listener(move |p, e: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            if let Some(reader) = p.readers.get_mut(&id)
                                && displayed.ptr_eq(&Arc::downgrade(&reader.sources))
                            {
                                reading::lists::toggle_block(
                                    &mut reader.rows,
                                    i,
                                    e.modifiers().shift,
                                );
                                cx.notify();
                            }
                        })),
                );
            }
            if let Some(c) = &line.callout {
                row = row
                    .bg(d.selected())
                    .text_color(reading::callout_color(c.kind, d.appearance.light))
                    .font_weight(FontWeight::SEMIBOLD);
                if let Some(folded) = c.fold {
                    let displayed = Arc::downgrade(&r.sources);
                    row = row.flex().gap_2().child(
                        div()
                            .id(("reader-fold", i))
                            .cursor_pointer()
                            .child(if folded { "▸" } else { "▾" })
                            .on_click(cx.listener(move |p, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(c) = p
                                    .readers
                                    .get_mut(&id)
                                    .filter(|r| displayed.ptr_eq(&Arc::downgrade(&r.sources)))
                                    .and_then(|r| r.rows.get_mut(i))
                                    .and_then(|l| l.callout.as_mut())
                                {
                                    if let Some(value) = &mut c.fold {
                                        *value = !*value;
                                    }
                                    cx.notify();
                                }
                            })),
                    );
                }
            }
            if line.layout.rule && line.code.is_none() && line.table.is_none() {
                let rule=div().w_full().h(px(1.)).bg(d.selected());
                page=page.child(self.source_row(d,id,r,row.py_3().child(rule),i,cx));
                continue;
            }
            if let Some(target) = r.pdf_pages.get(&i).or(line.pdf.as_ref()) {
                row = row.child(self.reader_pdf(d, id, i, target, cx));
            } else if let Some(attachment) = self.reader_attachment(d, i, line, cx) {
                row = row.child(attachment);
            } else if let Some(pic) = &line.picture {
                row = row.child(self.reader_picture(d, i, 0, pic, cx));
            } else if line.table.is_some() {
                row = row.py_0().min_w_0();
            } else {
                let mut start = line.layout.prefix_bytes;
                if line.layout.list_depth>0 && line.task.is_none() && !line.heading && line.code.is_none() {
                    let marker=reading::lists::marker_label(line.layout);
                    row=row.flex().items_start().child(div().min_w(px(23.)).flex_none()
                        .pr_2().text_right().text_color(d.accent()).child(marker));
                }
                if let Some(task) = line.task.clone() {
                    let displayed = Arc::downgrade(&r.sources);
                    start = "☐  ".len();
                    row = row.flex().items_start().child(
                        div()
                            .id(("reader-task", i))
                            .w(px(23.))
                            .flex_none()
                            .cursor_pointer()
                            .text_color(d.accent())
                            .child(if task.done { "☑" } else { "☐" })
                            .on_click(cx.listener(move |p, _, w, cx| {
                                cx.stop_propagation();
                                if p.readers
                                    .get(&id)
                                    .is_some_and(|r| displayed.ptr_eq(&Arc::downgrade(&r.sources)))
                                {
                                    p.reader_task(id, task.clone(), None, w, cx);
                                }
                            })),
                    );
                }
                row = row.child(self.reader_text(d, i, line, start..line.text.len(), cx));
            }
            page = page.child(self.source_row(d, id, r, row, i, cx));
        }
        if let Some(f) = find {
            f.wrap(page, &r.sources, cx)
        } else {
            page.into_any_element()
        }
    }

    pub(super) fn reader_source_runner(
        &self,
        id: EntityId,
        target: Option<reading::source::Target>,
        cx: &Context<Self>,
    ) -> impl Fn(reading::source::Action, &mut Window, &mut App) + Clone + use<> {
        use reading::source::{Action, Location};
        let view = cx.weak_entity();
        let owner = self.owner;
        let desk = self.desk.clone();
        move |action, w: &mut Window, cx: &mut App| {
            let Some(target) = &target else { return };
            let h = w.window_handle();
            let (view, desk, target) = (view.clone(), desk.clone(), target.clone());
            // The editor can live in this same window. Release the event borrow
            // before selecting it and keep the originating reader unborrowed.
            cx.defer(move |cx| {
                let _ = owner.update(cx, |_, main, cx| {
                    let _ = desk.update(cx, |d, cx| {
                        let Some(view) = view.upgrade() else { return };
                        let p = view.read(cx);
                        let current = p.id == Some(id)
                            && p.blank.active.is_none()
                            && p.palette.is_none()
                            && p.link_choice.is_none()
                            && d.window_tab(h)
                                .is_some_and(|t| t.e.entity_id() == id && !t.opening)
                            && p.readers.get(&id).is_some_and(|r| {
                                !r.loading
                                    && r.error.is_none()
                                    && target.page.ptr_eq(&Arc::downgrade(&r.sources))
                            });
                        let result = if current {
                            d.resolve_reader_action(Location::Window(h), &target, action, main, cx)
                        } else {
                            Err("Страница изменилась. Повторите действие в режиме чтения".into())
                        };
                        if result.is_ok() && matches!(action, Action::Reveal | Action::Bookmark) {
                            main.activate_window();
                        }
                        view.update(cx, |p, cx| {
                            if p.id == Some(id) {
                                p.format_error = result.err();
                                cx.notify();
                            }
                        });
                        cx.notify();
                    });
                });
            });
        }
    }

    fn source_row(
        &self,
        d: &Desk,
        id: EntityId,
        reader: &Reader,
        row: Stateful<Div>,
        i: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        use reading::source::Target;
        let line = &reader.rows[i];
        let target = Target::new(line, &reader.sources);
        let enabled = target.is_some();
        let run = self.reader_source_runner(id, target, cx);
        let row = if let Some(table) = &line.table {
            row.child(d.table_row(
                table,
                i,
                |range| self.reader_text(d, i, line, range, cx),
                run.clone(),
            ))
        } else {
            row
        };
        if !enabled {
            return row.into_any_element();
        }
        d.source_menu(row, line, run)
    }
    fn reader_text(
        &self,
        d: &Desk,
        i: usize,
        line: &vault::ReadingLine,
        range: std::ops::Range<usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        if range.is_empty() {
            return div().into_any_element();
        }
        let mut start = range.start;
        let mut flow = div().flex().flex_wrap().min_w_0().items_center();
        for (r, span) in &line.spans {
            if r.start < start || r.end > range.end || r.is_empty() {
                continue;
            }
            let item = match span {
                vault::Inline::Picture(pic) => self.reader_picture(d, i, r.start, pic, cx),
                vault::Inline::Formula(key) => {
                    let Some(view) = d.figures.view(key) else {
                        continue;
                    };
                    view
                }
                _ => continue,
            };
            if r.start > start {
                flow = flow.child(self.reader_run(d, i, line, start..r.start, cx));
            }
            flow = flow.child(item);
            start = r.end;
        }
        if start == range.start {
            return self.reader_run(d, i, line, range, cx);
        }
        if start < range.end {
            flow = flow.child(self.reader_run(d, i, line, start..range.end, cx));
        }
        flow.into_any_element()
    }
    pub(super) fn follow_reader_marker(&mut self,id:EntityId,index:usize,w:&Window,cx:&mut Context<Self>) {
        self.remember_current(w, cx);
        if let Some(reader) = self.readers.get_mut(&id) {
            Desk::reveal_reading_row(&mut reader.rows, index);
            reader.scroll.scroll_to_top_of_item(index);
            cx.notify();
        }
    }

    fn reader_run(
        &self,
        d: &Desk,
        i: usize,
        line: &vault::ReadingLine,
        range: std::ops::Range<usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let text = d.reader_range(line, range.clone(), self.reader_find.as_ref());
        let layout = text.layout().clone();
        let origin = line.origin.clone();
        let generation = self.id.and_then(|id| {
            self.readers
                .get(&id)
                .map(|r| (id, Arc::downgrade(&r.sources)))
        });
        let spans = line
            .spans
            .iter()
            .filter(|(r, _)| r.start >= range.start && r.end <= range.end)
            .cloned()
            .collect::<Vec<_>>();
        if spans.is_empty() {
            return text.into_any_element();
        }
        let hover_layout = layout.clone();
        let hover_page = generation.clone();
        let spans = std::rc::Rc::new(spans);
        let links = spans.clone();
        let base = range.start;
        let pointer_layout = layout.clone();
        let pointer_spans = spans.clone();
        let cursor = canvas(
            |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hit, w, _| {
                if hit.is_hovered(w)
                    && let Ok(at) = pointer_layout.index_for_position(w.mouse_position())
                    && pointer_spans.iter().any(|(r, _)| r.contains(&(base + at)))
                {
                    w.set_cursor_style(CursorStyle::PointingHand, &hit);
                }
            },
        )
        .absolute()
        .inset_0();
        div()
            .min_w_0()
            .relative()
            .when(
                links
                    .iter()
                    .any(|(_, a)| matches!(a, vault::Inline::Link { .. })),
                |d| {
                    d.on_mouse_move(cx.listener(move |p, e: &MouseMoveEvent, w, cx| {
                        let Some((id, page)) = &hover_page else {
                            return;
                        };
                        let Ok(at) = hover_layout.index_for_position(e.position) else {
                            return;
                        };
                        let Some((_, vault::Inline::Link { from, target })) =
                            links.iter().find(|(r, _)| r.contains(&(base + at)))
                        else {
                            return;
                        };
                        let Some(reader) = p.readers.get(id).filter(|r| {
                            p.id == Some(*id) && page.ptr_eq(&Arc::downgrade(&r.sources))
                        }) else {
                            return;
                        };
                        let h = w.window_handle();
                        let _ = p.desk.update(cx, |s, cx| {
                            if let Some(t) = s
                                .window_tab(h)
                                .filter(|t| t.e.entity_id() == *id && reader.current_for(t, cx))
                            {
                                s.reader_link_preview(
                                    t.e.clone(),
                                    Some(h),
                                    page.clone(),
                                    from,
                                    target,
                                    e,
                                    cx,
                                );
                            }
                        });
                    }))
                },
            )
            .id(SharedString::from(format!("read-span-{i}-{}", range.start)))
            .child(text)
            .child(cursor)
            .on_click(cx.listener(move |p, event: &ClickEvent, w, cx| {
                let Ok(at) = layout.index_for_position(event.position()) else {
                    return;
                };
                let Some((span, action)) =
                    spans.iter().find(|(r, _)| r.contains(&(at + range.start)))
                else {
                    return;
                };
                if let ClickEvent::Mouse(mouse) = event
                    && !layout
                        .index_for_position(mouse.down.position)
                        .is_ok_and(|down| span.contains(&(down + range.start)))
                {
                    return;
                }
                let Some((id, page)) = &generation else {
                    return;
                };
                if p.id != Some(*id)
                    || !p
                        .readers
                        .get(id)
                        .is_some_and(|r| page.ptr_eq(&Arc::downgrade(&r.sources)))
                {
                    return;
                }
                if matches!(
                    action,
                    vault::Inline::Link { .. }
                        | vault::Inline::Footnote(_)
                        | vault::Inline::Return(..)
                        | vault::Inline::Tag(_)
                ) {
                    cx.stop_propagation();
                }
                match action {
                    vault::Inline::Link { from, target } => p.route_from(
                        Cmd::clicked_link(from.clone(), target.clone(), event.modifiers(), false),
                        Some(links::Origin::Reading(*id, page.clone())),
                        None,
                        w,
                        cx,
                    ),
                    vault::Inline::Footnote(_) | vault::Inline::Return(..) => {
                        if let Some(origin) = &origin
                            && let Some(id) = p.id
                            && let Some(reader) = p.readers.get(&id)
                            && let Some(index) = Desk::footnote_row(&reader.rows, origin, action)
                        {
                            p.follow_reader_marker(id,index,w,cx);
                        }
                    }
                    vault::Inline::Tag(tag) => {
                        p.search_tag(
                            tag,
                            event.modifiers().control || event.modifiers().platform,
                            w,
                            cx,
                        );
                    }
                    _ => {}
                }
            }))
            .into_any_element()
    }

}

impl Popout {
    pub(super) fn mcp_window_find(
        &mut self,
        id: EntityId,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let h = w.window_handle();
        if self.id != Some(id)
            || self.blank.active.is_some()
            || self.field_sheet.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
            || self.picture.is_some()
            || self.blank.quick.is_some()
            || self.search.input.read(cx).is_composing()
        {
            return Err("Focus the selected note and close dialogs first");
        }
        let reading = self.readers.contains_key(&id);
        let path = self
            .desk
            .read_with(cx, |d, cx| {
                if d.mcp_dialog_open()
                    || d.window_slides.contains_key(&h.window_id())
                    || palette::Target::current(d, h) != Some(palette::Target::Editor(id))
                {
                    return Err("Window unavailable");
                }
                let tab = d
                    .window_tab(h)
                    .filter(|t| t.e.entity_id() == id && !t.opening && !t.e.read(cx).is_composing())
                    .ok_or("Note unavailable")?;
                Ok(tab.n.path.clone())
            })
            .map_err(|_| "Owner closed")??;
        if reading {
            return self.mcp_reading_find(id, &path, name, a, w, cx);
        }
        self.desk
            .update(cx, |d, cx| {
                let tab = d
                    .window_tab(h)
                    .filter(|t| t.e.entity_id() == id)
                    .ok_or("Note unavailable")?;
                d.editor_find(tab, name, a, w, cx)
            })
            .map_err(|_| "Owner closed")?
    }
}
