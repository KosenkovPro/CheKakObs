use super::*;
pub(crate) mod mcp;
const PAGE: usize = 6;
static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Go(usize),
    Follow(u64, usize, usize),
    Return,
    Number(usize),
    Overview(usize),
    Highlight(usize),
    Scroll(f32),
    Close,
}

#[derive(Clone, Copy)]
struct Anchor {
    row: usize,
    // Keep tracking late images and diagrams until the user scrolls.
    aligned: Option<Pixels>,
}

#[derive(Clone)]
struct SlidePosition {
    index: usize,
    scroll: ScrollHandle,
    anchor: Option<Anchor>,
}

pub(super) struct Show {
    deck: vault::Slides,
    history: std::collections::VecDeque<SlidePosition>,
    warning: Option<String>,
    reveal: std::rc::Rc<std::cell::Cell<Option<Anchor>>>,
    overview: Option<usize>,
    highlighted: usize,
    overview_scroll: ScrollHandle,
    number: usize,
    generation: u64,
    pub source: EntityId,
    pub index: usize,
    pub rows: Vec<vault::ReadingLine>,
    pub images: Arc<Vec<String>>,
    pub(super) scroll: ScrollHandle,
}
impl Show {
    pub fn from_tab(t: &Tab, desk: &Desk, cx: &App) -> vault::Result<Self> {
        let lang = desk.appearance.language;
        let editor = t.e.read(cx);
        if editor.is_composing() {
            return Err(lang
                .text(
                    "Завершите ввод перед показом",
                    "Finish composing text before presenting",
                )
                .into());
        }
        let deck = vault::Slides::new(t.n.clone(), editor.value().to_string())
            .with_reading_options(lang, desk.workspace.strict_line_breaks);
        let (rows, images) = Self::load(&deck, &desk.v, 0)?;
        Ok(Self {
            deck,
            overview: None,
            history: Default::default(),
            warning: None,
            reveal: Default::default(),
            highlighted: 0,
            overview_scroll: ScrollHandle::new(),
            number: 0,
            generation: SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            source: t.e.entity_id(),
            index: 0,
            rows,
            images: Arc::new(images),
            scroll: ScrollHandle::new(),
        })
    }
    pub fn seek(&mut self, v: &Vault, index: usize) -> vault::Result<()> {
        if index >= self.deck.count() || index == self.index {
            return Ok(());
        }
        let (rows, images) = Self::load(&self.deck, v, index)?;
        self.rows = rows;
        self.images = Arc::new(images);
        self.index = index;
        self.reveal.set(None);
        self.scroll = ScrollHandle::new();
        Ok(())
    }
    fn link(&self, v: &Vault, row: usize, span: usize) -> Option<&str> {
        let (_, vault::Inline::Link { from, target }) = self.rows.get(row)?.spans.get(span)? else {
            return None;
        };
        self.deck
            .local_link(v, from, target)
            .then_some(target.as_str())
    }

    fn follow(&mut self, v: &Vault, row: usize, span: usize) -> vault::Result<()> {
        let Some(target) = self.link(v, row, span) else {
            return Ok(());
        };
        let (index, source) = self.deck.destination(target)?;
        let origin = SlidePosition {
            index: self.index,
            scroll: self.scroll.clone(),
            anchor: self.reveal.get(),
        };
        // Resolve before replacing the current page. A hidden or truncated
        // destination leaves both the previous position and history untouched.
        let rendered = if index == self.index {
            self.deck.rendered_row(&self.rows, source)?
        } else {
            let (rows, images) = Self::load(&self.deck, v, index)?;
            let rendered = self.deck.rendered_row(&rows, source)?;
            self.rows = rows;
            self.images = Arc::new(images);
            self.index = index;
            rendered
        };
        if self.history.len() >= 64 {
            self.history.pop_front();
        }
        self.history.push_back(origin);
        self.scroll = ScrollHandle::new();
        self.reveal.set(Some(Anchor {
            row: rendered,
            aligned: None,
        }));
        Ok(())
    }

    // A scroll item may contain a whole callout with multiple nested rows.
    // Read the target's actual position after GPUI has laid out the slide.
    fn anchor(&self, index: usize, row: Div) -> Div {
        if self.reveal.get().map(|a| a.row) != Some(index) {
            return row;
        }
        let pending = self.reveal.clone();
        let scroll = self.scroll.clone();
        row.relative().child(
            canvas(
                move |bounds, window, _| {
                    let viewport = scroll.bounds();
                    let Some(anchor) = pending.get().filter(|a| a.row == index) else {
                        return;
                    };
                    if viewport.size.height <= px(0.) {
                        return;
                    }
                    let mut offset = scroll.offset();
                    // GPUI clamps the previous offset when the content shrinks.
                    // Any other displacement belongs to the user.
                    if anchor.aligned.is_some_and(|last| {
                        (last.clamp(-scroll.max_offset().y, px(0.)) - offset.y).abs() > px(0.5)
                    }) {
                        pending.set(None);
                        return;
                    }
                    let y = (offset.y + viewport.top() - bounds.top() + px(12.))
                        .clamp(-scroll.max_offset().y, px(0.));
                    if (offset.y - y).abs() > px(0.5) {
                        offset.y = y;
                        scroll.set_offset(offset);
                        window.on_next_frame(|w, _| w.refresh());
                    }
                    pending.set(Some(Anchor {
                        row: index,
                        aligned: Some(offset.y),
                    }));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
    }
    fn last_page(&self) -> usize {
        (self.deck.count() - 1) / PAGE * PAGE
    }

    pub(crate) fn apply(&mut self, v: &Vault, action: Action) -> vault::Result<()> {
        if let Action::Follow(generation, ..) = action
            && (generation != self.generation || self.overview.is_some())
        {
            return Ok(());
        }
        self.number = 0;
        self.warning = None;
        match action {
            Action::Follow(_, row, span) => self.warning = self.follow(v, row, span).err(),
            Action::Return => {
                if let Some(SlidePosition {
                    index,
                    scroll,
                    anchor,
                }) = self.history.back().cloned()
                {
                    if let Err(e) = self.seek(v, index) {
                        self.warning = Some(e)
                    } else {
                        self.reveal.set(anchor);
                        self.scroll = scroll;
                        self.history.pop_back();
                    }
                }
            }
            Action::Number(n) => self.number = n,
            Action::Go(index) => {
                self.seek(v, index)?;
                self.overview = None;
            }
            Action::Overview(start) => {
                let start = start.min(self.last_page());
                let slot = if self.overview.is_some() {
                    self.highlighted % PAGE
                } else {
                    self.index % PAGE
                };
                self.highlight((start + slot).min(self.deck.count() - 1));
            }
            Action::Highlight(index) => self.highlight(index),
            Action::Scroll(y) => {
                if self.overview.is_none() {
                    self.reveal.set(None);
                }
                let scroll = self.current_scroll();
                let max = f32::from(scroll.max_offset().y).max(0.);
                scroll.set_offset(point(px(0.), px(-y.clamp(0., max))));
            }
            Action::Close => return Ok(()),
        }
        self.generation = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    fn current_scroll(&self) -> &ScrollHandle {
        if self.overview.is_some() {
            &self.overview_scroll
        } else {
            &self.scroll
        }
    }

    fn highlight(&mut self, index: usize) {
        self.highlighted = index.min(self.deck.count() - 1);
        let start = self.highlighted / PAGE * PAGE;
        if self.overview != Some(start) {
            self.overview_scroll = ScrollHandle::new();
        }
        self.overview = Some(start);
        self.overview_scroll
            .scroll_to_item(self.highlighted - start);
    }

    pub fn key(&self, e: &KeyDownEvent) -> Option<Action> {
        let m = e.keystroke.modifiers;
        if hotkeys::close_view(&e.keystroke) {
            return Some(Action::Close);
        }
        if m.control || m.alt || m.platform {
            return None;
        }
        let key = e.keystroke.key.as_str();
        if e.is_held && matches!(key, "o" | "щ" | "escape" | "enter" | "space") {
            return None;
        }
        if let Some(start) = self.overview {
            return Some(match key {
                "escape" | "o" | "щ" => Action::Go(self.index),
                "home" => Action::Highlight(0),
                "end" => Action::Highlight(self.deck.count() - 1),
                "up" => Action::Highlight(self.highlighted.saturating_sub(1)),
                "down" => Action::Highlight(self.highlighted + 1),
                "enter" | "space" => Action::Go(self.highlighted),
                "pageup" | "left" => Action::Overview(start.saturating_sub(PAGE)),
                "pagedown" | "right" => Action::Overview(start + PAGE),
                _ => {
                    let local = key.parse::<usize>().ok()?.checked_sub(1)?;
                    if local >= PAGE || start + local >= self.deck.count() {
                        return None;
                    }
                    Action::Go(start + local)
                }
            });
        }
        if key.len() == 1
            && !m.shift
            && let Ok(digit) = key.parse::<usize>()
        {
            let n = self.number.checked_mul(10)?.checked_add(digit)?;
            return (n <= 99_999_999).then_some(Action::Number(n));
        }
        if self.number > 0 {
            match key {
                "escape" => return Some(Action::Number(0)),
                "backspace" => return Some(Action::Number(self.number / 10)),
                "enter" => {
                    return (self.number <= self.deck.count())
                        .then_some(Action::Go(self.number - 1));
                }
                _ => {}
            }
        }
        let y = -f32::from(self.scroll.offset().y);
        let prev = Action::Go(self.index.saturating_sub(1));
        Some(match key {
            "backspace" if !e.is_held && !self.history.is_empty() => Action::Return,
            "escape" => Action::Close,
            "o" | "щ" => Action::Overview(self.index / PAGE * PAGE),
            "up" => Action::Scroll(y - 80.),
            "down" => Action::Scroll(y + 80.),
            "space" if m.shift => prev,
            "pageup" | "left" => prev,
            "pagedown" | "right" | "space" | "enter" => Action::Go(self.index + 1),
            "home" => Action::Go(0),
            "end" => Action::Go(self.deck.count() - 1),
            _ => return None,
        })
    }
    fn load(
        deck: &vault::Slides,
        v: &Vault,
        index: usize,
    ) -> vault::Result<(Vec<vault::ReadingLine>, Vec<String>)> {
        let rows = deck.page(v, index)?.lines;
        let mut images = Vec::new();
        for row in &rows {
            for pic in
                row.picture
                    .iter()
                    .chain(row.spans.iter().filter_map(|(_, span)| match span {
                        vault::Inline::Picture(pic) => Some(pic),
                        _ => None,
                    }))
            {
                if images.len() < 32 && !images.contains(&pic.path) {
                    images.push(pic.path.clone());
                }
            }
        }
        Ok((rows, images))
    }
}
impl Desk {
    pub(super) fn start_slides(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&Cmd::Slides) {
            return;
        }
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        match Show::from_tab(t, self, cx) {
            Ok(show) => {
                self.slides = Some(show);
                self.view_focus.focus(w, cx);
            }
            Err(msg) => self.status = msg,
        }
        cx.notify();
    }
    pub(super) fn slide_to(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let Some(show) = self.slides.as_mut() else {
            return;
        };
        if !matches!(action, Action::Close) {
            match show.apply(&self.v, action) {
                Ok(()) => {
                    cx.notify();
                    return;
                }
                Err(e) => self.status = e,
            }
        }
        self.slides = None;
        self.focus_document(w, cx);
        cx.notify()
    }
    pub(super) fn slide_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.slides.as_ref().and_then(|s| s.key(e)) {
            self.slide_to(index, w, cx)
        }
    }
    fn slide_content(
        &self,
        link: &impl Fn(usize) -> Option<AnyElement>,
        row: &vault::ReadingLine,
        range: std::ops::Range<usize>,
    ) -> Div {
        let mut body = div()
            .min_w_0()
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center();
        let mut start = range.start;
        for (i, (r, span)) in row
            .spans
            .iter()
            .enumerate()
            .skip(row.spans.partition_point(|(r, _)| r.end <= range.start))
            .take_while(|(_, (r, _))| r.start < range.end)
        {
            if r.start < start || r.end > range.end {
                continue;
            }
            let item = match span {
                vault::Inline::Picture(pic) => Some(self.pictures.view(pic)),
                vault::Inline::Formula(f) => self.figures.view(f),
                vault::Inline::Link { .. } => link(i),
                _ => None,
            };
            if let Some(item) = item {
                if start < r.start {
                    body = body.child(self.styled_range(row, start..r.start))
                }
                body = body.child(item);
                start = r.end;
            }
        }
        if start < range.end {
            body = body.child(self.styled_range(row, start..range.end))
        }
        body
    }

    fn slide_table(
        &self,
        link: &impl Fn(usize) -> Option<AnyElement>,
        row: &vault::ReadingLine,
        table: &vault::ReadingRow,
        size: f32,
    ) -> Div {
        use vault::ColumnAlignment;
        let heading = table.original.row == table.original.header;
        let border = rgb(if self.appearance.light {
            0xd6d2df
        } else {
            0x47454f
        });
        let mut grid = div()
            .flex()
            .w_full()
            .flex_none()
            .min_w_0()
            .border_l_1()
            .border_b_1()
            .border_color(border)
            .text_size(px(size * 0.86))
            .line_height(px(size * 1.3))
            .when(heading, |d| {
                d.border_t_1()
                    .bg(self.panel())
                    .font_weight(FontWeight::SEMIBOLD)
            });
        for (j, range) in table.cells.iter().enumerate() {
            let align = table.original.align[j];
            let cell = div()
                .flex()
                .min_w_0()
                .flex_1()
                .px_2()
                .py_1()
                .border_r_1()
                .border_color(border)
                .when(align == ColumnAlignment::Right, |d| d.justify_end())
                .when(align == ColumnAlignment::Center, |d| d.justify_center());
            grid = grid.child(if range.is_empty() {
                cell.child(" ")
            } else {
                cell.child(self.slide_content(link, row, range.clone()))
            });
        }
        grid
    }

    fn slide_rows<T: 'static>(
        &self,
        show: &Show,
        size: f32,
        cx: &Context<T>,
        advance: fn(&mut T, Action, &mut Window, &mut Context<T>),
    ) -> Vec<Div> {
        let mut result = Vec::new();
        let mut skip_code = false;
        // Build one frame per callout, preserving nested frames and grouping
        // text, media, code and tables inside the same border.
        let mut stack: Vec<(usize, Div)> = Vec::new();
        let append = |stack: &mut Vec<(usize, Div)>, result: &mut Vec<Div>, child: Div| {
            if let Some((id, parent)) = stack.pop() {
                stack.push((id, parent.child(child)));
            } else {
                result.push(child);
            }
        };
        for (i, row) in show.rows.iter().enumerate() {
            while stack
                .last()
                .is_some_and(|(id, _)| Some(*id) != row.parent_callout)
            {
                if let Some((_, block)) = stack.pop() {
                    append(&mut stack, &mut result, block);
                }
            }
            if let Some(c) = &row.callout {
                let light = self.appearance.light;
                let color = reading::callout_color(c.kind, &c.identifier, light);
                let frame = reading::colors::callout_border(light, &c.identifier, color, size);
                stack.push((
                    i,
                    frame.apply(
                        div()
                            .w_full()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .bg(Rgba { a: 0.1, ..color })
                            .py_2()
                            .pr_2()
                            .my_1(),
                    ),
                ));
            }
            if let Some(code) = &row.code {
                if let Some(header) = &code.header {
                    skip_code = false;
                    if let Some(view) = header.diagram.as_ref().and_then(|f| self.figures.view(f)) {
                        append(
                            &mut stack,
                            &mut result,
                            show.anchor(i, div().w_full().flex_none().child(view)),
                        );
                        skip_code = !code.last;
                        continue;
                    }
                } else if skip_code {
                    skip_code = !code.last;
                    continue;
                }
            } else {
                skip_code = false
            }
            let generation = show.generation;
            let link = |span: usize| {
                show.link(&self.v, i, span)?;
                let range = row.spans[span].0.clone();
                Some(
                    div()
                        .child(self.styled_range(row, range.clone()))
                        .id(("slide-link", (i << 32) | span))
                        .role(Role::Button)
                        .aria_label(row.text[range].to_owned())
                        .cursor_pointer()
                        .hover(|d| d.bg(self.selected()))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            advance(s, Action::Follow(generation, i, span), w, cx)
                        }))
                        .into_any_element(),
                )
            };
            let mut element = self.slide_row(&link, row, size);
            if row.layout.quotes > 0 && row.callout.is_none() && row.parent_callout.is_none() {
                element = reading::colors::quote(self.appearance.light, size, self.accent()).wrap(
                    element,
                    row.layout.quotes,
                    size / 16.,
                );
            }
            append(&mut stack, &mut result, show.anchor(i, element));
        }
        while let Some((_, block)) = stack.pop() {
            append(&mut stack, &mut result, block);
        }
        result
    }
    fn slide_row(
        &self,
        link: &impl Fn(usize) -> Option<AnyElement>,
        row: &vault::ReadingLine,
        size: f32,
    ) -> Div {
        let mut line = div()
            .flex()
            .flex_wrap()
            .items_center()
            .w_full()
            .flex_shrink_0();
        if let Some(pic) = &row.picture {
            return line.justify_center().child(self.pictures.view(pic));
        }
        if row.code.is_some() {
            return line
                .map(crate::fonts::code_style)
                .text_size(px(size * 0.84))
                .line_height(px(size * 1.25))
                .bg(self.panel())
                .px_4()
                .child(if row.text.is_empty() {
                    " ".into()
                } else {
                    row.text.clone()
                });
        }
        if let Some(table) = &row.table {
            return self.slide_table(link, row, table, size);
        }
        if row.layout.rule {
            return div()
                .flex_none()
                .w_full()
                .my_3()
                .h(px(2.))
                .bg(self.selected());
        }
        if row.callout.is_none()
            && row.parent_callout.is_none()
            && row.depth > 0
            && row.layout.quotes == 0
        {
            line = line
                .pl_4()
                .border_l_2()
                .border_color(self.accent())
                .bg(self.panel());
        }
        let light = self.appearance.light;
        let style = reading::colors::tasks(light);
        if let Some(height) = reading::lists::paragraph_row(row.layout, style, size) {
            return line.h(height);
        }
        if row.heading {
            let scale = match row.heading_level {
                1 => 2.1,
                2 => 1.65,
                _ => 1.3,
            };
            let level = row.heading_level;
            let resolved = style.heading_size(level, size).unwrap_or(size * scale);
            line = reading::lists::heading_text(
                line.mt(reading::lists::heading_margin(row, style, size))
                    .line_height(px(resolved * 1.22)),
                style,
                level,
                size,
                resolved,
            )
            .when_some(
                reading::colors::get(light, &format!("--h{level}-color")),
                |line, color| line.text_color(color),
            )
            .mb_3();
        }
        if row.text.is_empty() {
            return line.h(px(size * 0.62));
        }
        let layout = row.layout;
        let mut start = layout.prefix_bytes;
        line = line.pl(px((layout.list_depth.saturating_sub(1).min(10) as f32
            * 1.15
            + if row.depth > 0 || row.callout.is_some() || row.parent_callout.is_some() {
                0.7
            } else {
                0.
            })
            * size));
        if let Some(task) = &row.task {
            start = "☐  ".len();
            line = line.child(div().mr_2().text_color(self.accent()).child(if task.done {
                "☑"
            } else {
                "☐"
            }));
            if task.done {
                line = line.opacity(0.65)
            }
        } else if let Some(marker) = layout.marker {
            let label = match marker {
                vault::ListMarker::Bullet => "•".into(),
                vault::ListMarker::Number(n) => format!("{n}."),
            };
            line = line.child(div().mr_2().text_color(self.accent()).child(label));
        }
        if let Some(c) = &row.callout {
            let color = reading::callout_color(c.kind, &c.identifier, self.appearance.light);
            line = line
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(
                    reading::callout_icons::element(c, self.appearance.light, color, size).mr_2(),
                )
        }
        line.child(
            self.slide_content(link, row, start..row.text.len())
                .flex_1(),
        )
    }
    pub(super) fn slide_view<T: 'static>(
        &self,
        show: &Show,
        w: &Window,
        cx: &Context<T>,
        advance: fn(&mut T, Action, &mut Window, &mut Context<T>),
    ) -> impl IntoElement {
        let width = f32::from(w.viewport_size().width);
        let height = f32::from(w.viewport_size().height);
        let size = (width / 44.).min(height / 25.).clamp(16., 40.);
        let count = show.deck.count();
        let lang = self.appearance.language;
        let button = |id: &'static str, label: &'static str, target: Action, enabled: bool| {
            let title = match id {
                "return-to-slide" => lang.text("Вернуться к слайду", "Return to slide"),
                "close-slides" => lang.text("Завершить показ", "End presentation"),
                "slide-list-prev" => lang.text("Предыдущая страница", "Previous page"),
                "slide-list-next" => lang.text("Следующая страница", "Next page"),
                "slide-return" => lang.text(
                    "Вернуться после перехода (Backspace)",
                    "Return from link (Backspace)",
                ),
                "slide-back" => lang.text("Предыдущий слайд", "Previous slide"),
                _ => lang.text("Следующий слайд", "Next slide"),
            };
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(title)
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
                .w(px(44.))
                .h(px(42.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(26.))
                .rounded_md()
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|d| d.bg(self.selected()))
                        .text_color(self.accent())
                        .on_click(cx.listener(move |s, _, w, cx| advance(s, target, w, cx)))
                })
                .when(!enabled, |d| d.opacity(0.28))
                .child(label)
        };
        if let Some(start) = show.overview {
            let current = show.index;
            let end = (start + PAGE).min(count);
            let mut list = div()
                .id("slide-overview-list")
                .track_scroll(&show.overview_scroll)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll();
            for index in start..end {
                let text = show
                    .deck
                    .label(index)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| lang.text("Пустой слайд", "Empty slide").to_owned());
                list = list.child(
                    div()
                        .id(("slide-thumbnail", index))
                        .role(Role::Button)
                        .aria_label(format!(
                            "{} {} · {text}",
                            lang.text("Слайд", "Slide"),
                            index + 1
                        ))
                        .border_1()
                        .border_color(if index == show.highlighted {
                            self.accent()
                        } else {
                            rgba(0)
                        })
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .mb_1()
                        .rounded_md()
                        .when(index == current, |d| d.bg(self.selected()))
                        .hover(|d| d.bg(self.selected()))
                        .child(
                            div()
                                .text_sm()
                                .text_color(self.accent())
                                .w(px(60.))
                                .child(format!("№ {}", index + 1)),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(text))
                        .child(
                            div()
                                .text_sm()
                                .opacity(0.65)
                                .child(format!("{}", index - start + 1)),
                        )
                        .on_click(
                            cx.listener(move |s, _, w, cx| advance(s, Action::Go(index), w, cx)),
                        ),
                );
            }
            return div()
                .id("slide-overview")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(self.panel())
                .child(
                    div()
                        .w(relative(0.9))
                        .max_w(px(900.))
                        .h(relative(0.9))
                        .max_h(px(540.))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .child(format!(
                                    "{} · {}–{} {} {}", lang.text("Обзор слайдов", "Slide overview"),
                                    start + 1, end, lang.text("из", "of"), count
                                ))
                                .child(button("return-to-slide", "×", Action::Go(current), true)),
                        )
                        .child(list)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .text_sm()
                                        .opacity(0.7)
                                        .child(lang.text("↑ ↓  Выбор    Enter / 1–6  Открыть    ← →  Страницы    Esc  Назад", "↑ ↓  Select    Enter / 1–6  Open    ← →  Pages    Esc  Back")),
                                )
                                .child(button(
                                    "slide-list-prev",
                                    "←",
                                    Action::Overview(start.saturating_sub(PAGE)),
                                    start > 0,
                                ))
                                .child(button(
                                    "slide-list-next",
                                    "→",
                                    Action::Overview(start + PAGE),
                                    end < count,
                                )),
                        ),
                )
                .into_any_element();
        }
        let start = show.index / PAGE * PAGE;
        div()
            .id("slide-show")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .flex_col()
            .bg(rgb(if self.appearance.light {
                0xffffff
            } else {
                0x17151e
            }))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .pt_2()
                    .when_some(show.warning.clone(), |row, msg| {
                        row.child(div().flex_1().truncate().child(msg))
                    })
                    .when(!show.history.is_empty(), |row| {
                        row.child(button("slide-return", "↩", Action::Return, true))
                    })
                    .when(show.number > 0, |row| {
                        row.child(div().rounded_md().bg(self.selected()).px_3().py_1().child(
                            if show.number <= count {
                                format!(
                                    "{} {}  ·  {}",
                                    lang.text("Слайд", "Slide"),
                                    show.number,
                                    lang.text("Enter для перехода", "Enter to jump")
                                )
                            } else {
                                format!(
                                    "{} {} {} 1–{}  ·  Esc",
                                    lang.text("Слайд", "Slide"),
                                    show.number,
                                    lang.text("вне диапазона", "outside range"),
                                    count
                                )
                            },
                        ))
                    })
                    .child(button("close-slides", "×", Action::Close, true)),
            )
            .child(
                div()
                    .id("slide-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&show.scroll)
                    .child(
                        div()
                            .min_h_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .py_4()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .w(relative(0.8))
                                    .max_w(px(1440.))
                                    .text_size(px(size))
                                    .line_height(px(size * 1.5))
                                    .children(self.slide_rows(show, size, cx, advance)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .pb_2()
                    .child(
                        div()
                            .id("slide-counter")
                            .role(Role::Button)
                            .aria_label(lang.text("Обзор слайдов", "Slide overview"))
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .hover(|d| d.bg(self.selected()))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                advance(s, Action::Overview(start), w, cx)
                            }))
                            .child(format!(
                                "{}  ·  {} / {}",
                                lang.text("Обзор", "Overview"),
                                show.index + 1,
                                count
                            )),
                    )
                    .child(button(
                        "slide-back",
                        "←",
                        Action::Go(show.index.saturating_sub(1)),
                        show.index > 0,
                    ))
                    .child(button(
                        "slide-forward",
                        "→",
                        Action::Go(show.index + 1),
                        show.index + 1 < count,
                    )),
            )
            .child(
                div()
                    .h(px(3.))
                    .w(relative((show.index + 1) as f32 / count as f32))
                    .bg(self.accent()),
            )
            .into_any_element()
    }
}
