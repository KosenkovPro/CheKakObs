use super::*;

pub(super) struct Show {
    deck: vault::Slides,
    pub index: usize,
    pub rows: Vec<vault::ReadingLine>,
    pub images: Arc<Vec<String>>,
    pub(super) scroll: ScrollHandle,
}
impl Show {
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
        let t = &self.tabs[self.active];
        let editor = t.e.read(cx);
        if editor.is_composing() {
            return;
        }
        let deck = vault::Slides::new(t.n.clone(), editor.value().to_string());
        match Show::load(&deck, &self.v, 0) {
            Ok((rows, images)) => {
                self.slides = Some(Show {
                    deck,
                    index: 0,
                    rows,
                    images: Arc::new(images),
                    scroll: ScrollHandle::new(),
                });
                self.view_focus.focus(w, cx);
            }
            Err(msg) => self.status = msg,
        }
        cx.notify();
    }
    fn slide_to(&mut self, index: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(show) = self.slides.as_mut() else {
            return;
        };
        if let Some(i) = index {
            if i >= show.deck.count() || i == show.index {
                return;
            }
            match Show::load(&show.deck, &self.v, i) {
                Ok((rows, images)) => {
                    show.rows = rows;
                    show.index = i;
                    show.images = Arc::new(images);
                    show.scroll = ScrollHandle::new();
                }
                Err(e) => {
                    self.status = e;
                    self.slides = None;
                    self.focus_document(w, cx)
                }
            }
        } else {
            self.slides = None;
            self.focus_document(w, cx);
        }
        cx.notify()
    }
    pub(super) fn slide_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(show) = &self.slides else { return };
        let m = e.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        let index = match e.keystroke.key.as_str() {
            "escape" => None,
            "left" | "pageup" => Some(show.index.saturating_sub(1)),
            "right" | "pagedown" | "space" => Some(show.index + 1),
            "home" => Some(0),
            "end" => Some(show.deck.count() - 1),
            _ => return,
        };
        self.slide_to(index, w, cx)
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
                .font_family("Consolas")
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
        if row.depth > 0 || row.callout.is_some() || row.parent_callout.is_some() {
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
        let mut start = 0;
        for (r, span) in &row.spans {
            if let vault::Inline::Picture(pic) = span {
                if start < r.start {
                    line = line.child(self.styled_range(row, start..r.start))
                }
                line = line.child(self.pictures.view(pic));
                start = r.end;
            }
        }
        if start < row.text.len() {
            line = line.child(self.styled_range(row, start..row.text.len()))
        }
        line
    }
    pub(super) fn slide_view(
        &self,
        show: &Show,
        w: &Window,
        cx: &Context<Self>,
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
                            .on_click(cx.listener(move |s, _, w, cx| s.slide_to(target, w, cx)))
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
                                    .children(
                                        show.rows.iter().map(|line| self.slide_row(line, size)),
                                    ),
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
