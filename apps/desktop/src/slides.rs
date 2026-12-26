use super::*;

pub(super) struct Show {
    deck: vault::Slides,
    pub source: EntityId,
    pub index: usize,
    pub rows: Vec<vault::ReadingLine>,
    pub images: Arc<Vec<String>>,
    pub(super) scroll: ScrollHandle,
}
impl Show {
    pub fn from_tab(t: &Tab, v: &Vault, cx: &App) -> vault::Result<Self> {
        let editor = t.e.read(cx);
        if editor.is_composing() {
            return Err("Завершите ввод перед показом".into());
        }
        let deck = vault::Slides::new(t.n.clone(), editor.value().to_string());
        let (rows, images) = Self::load(&deck, v, 0)?;
        Ok(Self {
            deck,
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
        self.scroll = ScrollHandle::new();
        Ok(())
    }
    pub fn key(&self, e: &KeyDownEvent) -> Option<Option<usize>> {
        let m = e.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return None;
        }
        let prev = Some(self.index.saturating_sub(1));
        let next = Some(self.index + 1);
        Some(match e.keystroke.key.as_str() {
            "escape" => None,
            "space" if m.shift => prev,
            "pageup" | "left" => prev,
            "pagedown" | "right" | "space" | "enter" => next,
            "home" => Some(0),
            "end" => Some(self.deck.count() - 1),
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
        match Show::from_tab(t, &self.v, cx) {
            Ok(show) => {
                self.slides = Some(show);
                self.view_focus.focus(w, cx);
            }
            Err(msg) => self.status = msg,
        }
        cx.notify();
    }
    pub(super) fn slide_to(
        &mut self,
        index: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(show) = self.slides.as_mut() else {
            return;
        };
        if let Some(i) = index {
            match show.seek(&self.v, i) {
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
    fn slide_content(&self, row: &vault::ReadingLine, range: std::ops::Range<usize>) -> Div {
        let mut body = div()
            .min_w_0()
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center();
        let mut start = range.start;
        for (r, span) in row
            .spans
            .iter()
            .skip(row.spans.partition_point(|(r, _)| r.end <= range.start))
            .take_while(|(r, _)| r.start < range.end)
        {
            if r.start < start || r.end > range.end {
                continue;
            }
            let item = match span {
                vault::Inline::Picture(pic) => Some(self.pictures.view(pic)),
                vault::Inline::Formula(f) => self.figures.view(f),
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

    fn slide_table(&self, row: &vault::ReadingLine, table: &vault::ReadingRow, size: f32) -> Div {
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
                cell.child(self.slide_content(row, range.clone()))
            });
        }
        grid
    }

    fn slide_rows(&self, show: &Show, size: f32) -> Vec<Div> {
        let mut result = Vec::new();
        let mut skip_code = false;
        for row in &show.rows {
            if let Some(code) = &row.code {
                if let Some(header) = &code.header {
                    skip_code = false;
                    if let Some(view) = header.diagram.as_ref().and_then(|f| self.figures.view(f)) {
                        result.push(div().w_full().flex_none().child(view));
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
            result.push(self.slide_row(row, size));
        }
        result
    }
    fn slide_row(&self, row: &vault::ReadingLine, size: f32) -> Div {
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
                .font_family(crate::fonts::mono())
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
            return self.slide_table(row, table, size);
        }
        if row.layout.rule {
            return div()
                .flex_none()
                .w_full()
                .my_3()
                .h(px(2.))
                .bg(self.selected());
        }
        if row.depth > 0
            || row.callout.is_some()
            || row.parent_callout.is_some()
            || row.layout.quotes > 0
        {
            line = line
                .pl_4()
                .border_l_2()
                .border_color(self.accent())
                .bg(self.panel());
        }
        if row.heading {
            let scale = match row.heading_level {
                1 => 2.1,
                2 => 1.65,
                _ => 1.3,
            };
            line = line
                .text_size(px(size * scale))
                .line_height(px(size * scale * 1.22))
                .font_weight(FontWeight::SEMIBOLD)
                .mb_3();
        }
        if row.text.is_empty() {
            return line.h(px(size * 0.62));
        }
        let layout = row.layout;
        let mut start = layout.prefix_bytes;
        line = line.pl(px((layout.list_depth.saturating_sub(1).min(10) as f32
            * 1.15
            + if layout.quotes > 0
                || row.depth > 0
                || row.callout.is_some()
                || row.parent_callout.is_some()
            {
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
        if row.callout.is_some() {
            line = line
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(self.accent())
        }
        line.child(self.slide_content(row, start..row.text.len()).flex_1())
    }
    pub(super) fn slide_view<T: 'static>(
        &self,
        show: &Show,
        w: &Window,
        cx: &Context<T>,
        advance: fn(&mut T, Option<usize>, &mut Window, &mut Context<T>),
    ) -> impl IntoElement {
        let width = f32::from(w.viewport_size().width);
        let height = f32::from(w.viewport_size().height);
        let size = (width / 44.).min(height / 25.).clamp(16., 40.);
        let count = show.deck.count();
        let button =
            |id: &'static str, label: &'static str, target: Option<usize>, enabled: bool| {
                div()
                    .id(id)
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
            .child(div().flex().justify_end().px_4().pt_2().child(button(
                "close-slides",
                "×",
                None,
                true,
            )))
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
                                    .children(self.slide_rows(show, size)),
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
                            .opacity(0.7)
                            .child(format!("{} / {}", show.index + 1, count)),
                    )
                    .child(button(
                        "slide-back",
                        "←",
                        Some(show.index.saturating_sub(1)),
                        show.index > 0,
                    ))
                    .child(button(
                        "slide-forward",
                        "→",
                        Some(show.index + 1),
                        show.index + 1 < count,
                    )),
            )
            .child(
                div()
                    .h(px(3.))
                    .w(relative((show.index + 1) as f32 / count as f32))
                    .bg(self.accent()),
            )
    }
}
