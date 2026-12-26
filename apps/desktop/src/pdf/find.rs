use super::*;
use std::{cell::Cell, ops::Range, rc::Rc};
use vault::{PdfHit, PdfText};

#[derive(Copy, Clone, PartialEq)]
struct Geometry {
    page: u32,
    paper: Size<Pixels>,
    viewport: Size<Pixels>,
}

// Prefer the centre of a short hit. For a line wider than the viewport
// leave its beginning visible and a margin for the preceding characters.
fn reveal_axis(edge: Pixels, end: Pixels, viewport: Pixels, limit: Pixels) -> Pixels {
    let start = if end - edge + px(32.) > viewport {
        edge - px(16.)
    } else {
        (edge + end - viewport) * 0.5
    };
    -start.clamp(px(0.), limit)
}
#[derive(Clone, Copy)]
enum Filter {
    Case,
    Settings,
    Whole,
    Marks,
    All,
}
pub(crate) struct Find {
    options: vault::PdfSearch,
    expanded: bool,
    highlight_all: bool,
    revision: u64,
    pub(crate) input: Entity<InputState>,
    pages: Arc<Vec<PdfText>>,
    stamp: Stamp,
    pub(crate) error: Option<String>,
    pub(crate) hits: Vec<PdfHit>,
    index: usize,
    anchor: Option<Range<usize>>,
    selected: Option<PdfHit>,
    imported_color: Option<u32>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    shown: Rc<Cell<Option<Geometry>>>,
    pub(crate) pending: bool,
    _events: Subscription,
    _request: Arc<()>,
}
fn load(v: &Vault, path: &str, cancel: impl Fn() -> bool) -> vault::Result<(Stamp, Vec<PdfText>)> {
    let stamp = v.pdf_stamp(path);
    let (body, n) = isolated_until(&v.pdf_bytes(path)?, 0, &["--pdf-render-stdio"], cancel)?;
    let pages: Vec<PdfText> = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    if pages.len() != n as usize || stamp.is_none() || stamp != v.pdf_stamp(path) {
        return Err("PDF изменился во время поиска".into());
    }
    if pages.iter().all(|p| p.text.trim().is_empty()) {
        return Err("Нет доступного текста".into());
    }
    Ok((stamp, pages))
}
impl Find {
    #[cfg(all(test, windows))]
    pub(crate) fn test_position(&self, i: usize) -> Point<Pixels> {
        let b = self.bounds.get();
        let [l, t, r, bot] = self.pages[0].glyphs[i].1.map(|n| n as f32 / 65535.);
        b.origin
            + point(
                b.size.width * ((l + r) / 2.),
                b.size.height * ((t + bot) / 2.),
            )
    }
    #[cfg(all(test, windows))]
    pub(crate) fn assert_visible(&self, index: usize, scroll: &ScrollHandle) {
        assert_eq!(self.index, index);
        let hit = &self.hits[index];
        let b = self.bounds.get();
        let viewport = scroll.bounds();
        let [l, t, r, bot] = self.pages[hit.page as usize - 1].rects(hit.range.clone())[0]
            .map(|x| x as f32 / 65535.);
        for (x, y) in [(l, t), (r, bot)] {
            let p = b.origin + point(b.size.width * x, b.size.height * y);
            assert!(
                viewport.contains(&p),
                "{index} {p:?} outside {viewport:?}, paper {b:?}, offset {:?}",
                scroll.offset()
            );
        }
    }
    pub(super) fn select(&mut self, t: &mut PdfTarget, delta: isize) {
        if self.hits.is_empty() {
            return;
        }
        self.index = (self.index as isize + delta).rem_euclid(self.hits.len() as isize) as usize;
        t.page = self.hits[self.index].page;
        self.shown.set(None);
        self.selected = None;
        self.anchor = None;
    }
    pub(super) fn current(&self, page: u32) -> Option<&PdfHit> {
        self.selected
            .as_ref()
            .or_else(|| self.hits.get(self.index))
            .filter(|h| h.page == page)
    }
    pub(super) fn selected_rect(&self, page: u32) -> Option<[u16; 4]> {
        let range = self.current(page)?.range.clone();
        let marks = self.pages.get(page.checked_sub(1)? as usize)?.rects(range);
        marks.into_iter().reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        })
    }
    pub(super) fn text(&self, page: u32) -> Option<&str> {
        self.pages
            .get(page as usize - 1)?
            .text
            .get(self.current(page)?.range.clone())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
    pub(super) fn stale(&self, stamp: Stamp) -> bool {
        self.stamp.is_some() && self.stamp != stamp
    }
    fn drag(&mut self, page: u32, pos: Point<Pixels>, start: bool) {
        if start {
            self.anchor = None;
            self.selected = None;
            self.imported_color = None;
        }
        let b = self.bounds.get();
        if !b.contains(&pos) {
            return;
        }
        let p = pos - b.origin;
        let x = (p.x / b.size.width * 65535.) as u16;
        let y = (p.y / b.size.height * 65535.) as u16;
        let Some(range) = self.pages.get(page as usize - 1).and_then(|p| p.at(x, y)) else {
            return;
        };
        if start {
            self.anchor = Some(range.clone());
        }
        if let Some(a) = &self.anchor {
            self.selected = Some(PdfHit {
                page,
                range: a.start.min(range.start)..a.end.max(range.end),
            });
        }
    }
    pub(crate) fn visible_hits(&self, page: u32) -> impl Iterator<Item = &PdfHit> {
        self.hits
            .iter()
            .enumerate()
            .filter(move |(i, h)| h.page == page && (self.highlight_all || *i == self.index))
            .map(|(_, h)| h)
            .chain(self.selected.iter().filter(move |h| h.page == page))
    }
    pub(super) fn overlay(
        &self,
        page: u32,
        ratio: f32,
        scroll: ScrollHandle,
        cx: &Context<Desk>,
    ) -> impl IntoElement {
        let bounds = self.bounds.clone();
        let shown = self.shown.clone();
        let mut target = None;
        let mut marks = vec![];
        if let Some(layer) = self.pages.get(page as usize - 1) {
            for hit in self.visible_hits(page) {
                let color = if self.selected.as_ref() == Some(hit) {
                    self.imported_color
                        .map_or(0x569bff88, |rgb| (rgb << 8) | 0x88)
                } else if self.current(page) == Some(hit) {
                    0xff880099
                } else {
                    0xffe25270
                };
                let rects = layer.rects(hit.range.clone());
                if self.current(page) == Some(hit) {
                    target = rects.first().copied()
                }
                marks.extend(rects.into_iter().map(|b| (b, color)));
            }
        }
        div()
            .absolute()
            .inset_0()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    s.view_focus.focus(w, cx);
                    if let Some(f) = &mut s.pdf.find {
                        f.drag(page, e.position, true);
                        cx.notify()
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if e.dragging()
                    && let Some(f) = &mut s.pdf.find
                {
                    f.drag(page, e.position, false);
                    cx.notify()
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| {
                    if let Some(f) = &mut s.pdf.find {
                        f.anchor = None
                    }
                }),
            )
            .child(
                canvas(
                    move |b, w, _| {
                        let width = b.size.width.min(b.size.height * ratio);
                        let height = width / ratio;
                        let fit = Bounds::new(
                            b.center() - point(width * 0.5, height * 0.5),
                            size(width, height),
                        );
                        bounds.set(fit);
                        let viewport = scroll.bounds().size;
                        let geometry = Geometry {
                            page,
                            paper: fit.size,
                            viewport,
                        };
                        // Ordinary scrolling changes only the origin. Do not recenter on every frame.
                        if shown.replace(Some(geometry)) != Some(geometry)
                            && let Some(rect) = target
                        {
                            let [l, t, r, b] = rect.map(|v| v as f32 / 65535.);
                            let max = scroll.max_offset();
                            let offset = point(
                                reveal_axis(width * l, width * r, viewport.width, max.x),
                                reveal_axis(height * t, height * b, viewport.height, max.y),
                            );
                            if scroll.offset() != offset {
                                scroll.set_offset(offset);
                                w.request_animation_frame()
                            }
                        }
                        fit
                    },
                    move |_, fit, w, _| {
                        for (rect, color) in marks {
                            let [l, t, r, b] = rect.map(|v| v as f32 / 65535.);
                            let origin =
                                fit.origin + point(fit.size.width * l, fit.size.height * t);
                            w.paint_quad(fill(
                                Bounds::new(
                                    origin,
                                    size(fit.size.width * (r - l), fit.size.height * (b - t)),
                                ),
                                rgba(color),
                            ))
                        }
                    },
                )
                .size_full(),
            )
    }
}
impl Desk {
    pub(crate) fn find_pdf(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_text_layer(None, w, cx)
    }
    pub(super) fn open_text_layer(
        &mut self,
        imported: Option<(u32, [u32; 4])>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = &self.pdf.active else { return };
        self.pdf.region = None;
        if let Some(f) = &self.pdf.find {
            f.input.update(cx, |i, cx| i.focus(w, cx));
            return;
        }
        let path = t.path.clone();
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Найти в PDF"));
        let events = cx.subscribe(
            &input,
            |s, _, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change) {
                    s.match_pdf(cx)
                }
            },
        );
        if imported.is_none() {
            input.update(cx, |i, cx| i.focus(w, cx));
        }
        self.pdf.message.clear();
        let request = Arc::new(());
        let work = Arc::downgrade(&request);
        self.pdf.find = Some(Find {
            _request: request,
            input: input.clone(),
            options: Default::default(),
            expanded: false,
            highlight_all: true,
            revision: 0,
            pages: Default::default(),
            stamp: None,
            error: None,
            hits: vec![],
            index: 0,
            anchor: None,
            selected: None,
            imported_color: None,
            bounds: Default::default(),
            shown: Default::default(),
            pending: true,
            _events: events,
        });
        let v = self.v.clone();
        let task = cx
            .background_executor()
            .spawn(async move { load(&v, &path, || work.strong_count() == 0) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(f) = &mut s.pdf.find else { return };
                if f.input != input {
                    return;
                }
                f.pending = false;
                match result {
                    Ok((stamp, pages)) => {
                        f.stamp = stamp;
                        f.pages = Arc::new(pages);
                        if let Some((page, points)) = imported
                            && f.revision == 0
                            && s.pdf
                                .active
                                .as_ref()
                                .is_some_and(|t| t.page == page && t.selection() == Some(points))
                            && input.read(cx).value().is_empty()
                        {
                            let range = f
                                .pages
                                .get((page - 1) as usize)
                                .and_then(|layer| layer.imported_selection(points));
                            if let Some(range) = range {
                                f.imported_color = s.pdf.active.as_ref().and_then(|t| t.color);
                                f.selected = Some(PdfHit { page, range });
                                f.shown.set(None);
                                s.pdf.message =
                                    "Выделение восстановлено приблизительно. Проверьте текст"
                                        .into();
                            } else {
                                s.pdf.message =
                                    "Разметка текста отличается. Открыта страница без выделения"
                                        .into();
                            }
                        } else {
                            s.match_pdf(cx)
                        }
                    }
                    Err(e) => f.error = Some(e),
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
    fn match_pdf(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &mut self.pdf.find else { return };
        f.selected = None;
        f.revision += 1;
        let revision = f.revision;
        let options = f.options;
        f.hits.clear();
        f.index = 0;
        cx.notify();
        if f.pages.is_empty() {
            return;
        }
        let input = f.input.clone();
        let query = input.read(cx).value();
        if query.trim().is_empty() {
            f.pending = false;
            return;
        }
        let pages = f.pages.clone();
        f.pending = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            let valid = this.read_with(cx, |s, cx| {
                s.pdf.find.as_ref().is_some_and(|f| {
                    f.input == input && f.revision == revision && input.read(cx).value() == query
                })
            });
            if !matches!(valid, Ok(true)) {
                return;
            }
            let q = query.clone();
            let hits = cx
                .background_executor()
                .spawn(async move { options.matches(&pages, &q) })
                .await;
            let _ = this.update(cx, |s, cx| {
                if let Some(f) = &mut s.pdf.find
                    && f.input == input
                    && f.revision == revision
                    && input.read(cx).value() == query
                    && let Some(t) = &mut s.pdf.active
                {
                    f.hits = hits;
                    f.pending = false;
                    let page = t.page;
                    f.select(t, 0);
                    if page != t.page {
                        s.pdf.scroll.set_offset(Default::default())
                    }
                    cx.notify()
                }
            });
        })
        .detach()
    }
    fn toggle_pdf_filter(&mut self, filter: Filter, w: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &mut self.pdf.find else { return };
        let flag = match filter {
            Filter::Case => &mut f.options.case_sensitive,
            Filter::Settings => &mut f.expanded,
            Filter::Whole => &mut f.options.whole_words,
            Filter::Marks => &mut f.options.diacritics,
            Filter::All => &mut f.highlight_all,
        };
        *flag = !*flag;
        f.input.update(cx, |i, cx| i.focus(w, cx));
        if matches!(filter, Filter::Settings | Filter::All) {
            cx.notify()
        } else {
            self.match_pdf(cx)
        }
    }
    pub(super) fn find_bar(&self, f: &Find, compact: bool, cx: &Context<Self>) -> impl IntoElement {
        let status = if let Some(e) = &f.error {
            e.clone()
        } else if f.pending {
            "Поиск…".into()
        } else if f.hits.is_empty() {
            if f.input.read(cx).value().trim().is_empty() {
                "Выделите текст мышью".into()
            } else {
                "Нет совпадений".into()
            }
        } else {
            format!(
                "{} / {}{}",
                f.index + 1,
                f.hits.len(),
                if f.hits.len() == 10000 { "+" } else { "" }
            )
        };
        let button = |filter: Filter, label: &'static str, tip: &'static str, active: bool| {
            let index = filter as usize;
            let d = div()
                .id(("pdf-filter", index))
                .relative()
                .cursor_pointer()
                .flex_none()
                .rounded_sm()
                .px_2()
                .py_1()
                .when(active, |d| d.bg(rgb(0x5e488c)))
                .hover(|d| d.bg(rgb(0x544e66)))
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip).build(w, cx))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| s.toggle_pdf_filter(filter, w, cx)));
            #[cfg(all(test, windows))]
            let d = d.child(
                canvas(
                    move |b, _, _| {
                        crate::smoke::PDF_FILTERS
                            .with(|buttons| buttons.borrow_mut()[index] = Some(b.center()))
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
            d
        };
        let mut bar = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .px_3()
            .py_1()
            .gap_1()
            .text_sm()
            .child(div().min_w(px(130.)).flex_1().child(Input::new(&f.input)))
            .child(status)
            .child(button(
                Filter::Case,
                "Aa",
                "Учитывать регистр",
                f.options.case_sensitive,
            ))
            .child(button(
                Filter::Settings,
                "⚙",
                "Параметры поиска",
                f.expanded || f.options.whole_words || f.options.diacritics || !f.highlight_all,
            ));
        for (i, (action, label)) in [
            ("prev-hit", "↑"),
            ("next-hit", "↓"),
            ("copy-text", "Копировать"),
            ("quote", "Цитата"),
            ("area", "Ссылка на область"),
            ("close-find", "×"),
        ]
        .into_iter()
        .enumerate()
        {
            bar = bar.child(
                div()
                    .id(("pdf-find", i))
                    .cursor_pointer()
                    .flex_none()
                    .px(if compact { px(5.) } else { px(8.) })
                    .py_1()
                    .rounded_sm()
                    .hover(|d| d.bg(rgb(0x454451)))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| s.pdf_key(action, w, cx))),
            )
        }
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(bar)
            .when(f.expanded, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .px_3()
                        .pb_1()
                        .text_sm()
                        .child(button(
                            Filter::Whole,
                            "Слово целиком",
                            "Искать только целые слова",
                            f.options.whole_words,
                        ))
                        .child(button(
                            Filter::Marks,
                            "Диакритика",
                            "Учитывать диакритические знаки",
                            f.options.diacritics,
                        ))
                        .child(button(
                            Filter::All,
                            "Выделить все",
                            "Подсветить все совпадения",
                            f.highlight_all,
                        )),
                )
            })
    }
}

impl Find {
    pub(super) fn mcp_state(&self, page: u32, cx: &App) -> serde_json::Value {
        let query = self.input.read(cx).value();
        serde_json::json!({"query":query.chars().take(512).collect::<String>(),"queryTruncated":query.chars().nth(512).is_some(),
            "pending":self.pending,"error":self.error,"matches":self.hits.len(),"index":self.hits.get(self.index).map(|_|self.index),
            "hasSelection":self.text(page).is_some(),"caseSensitive":self.options.case_sensitive,"wholeWords":self.options.whole_words,
            "diacritics":self.options.diacritics,"highlightAll":self.highlight_all})
    }
}
impl Desk {
    pub(super) fn mcp_pdf_search(
        &mut self,
        query: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.find_pdf(w, cx);
        let Some(f) = &mut self.pdf.find else { return };
        f.options.case_sensitive = a["caseSensitive"]
            .as_bool()
            .unwrap_or(f.options.case_sensitive);
        f.options.whole_words = a["wholeWords"].as_bool().unwrap_or(f.options.whole_words);
        f.options.diacritics = a["diacritics"].as_bool().unwrap_or(f.options.diacritics);
        f.highlight_all = a["highlightAll"].as_bool().unwrap_or(f.highlight_all);
        f.input
            .update(cx, |field, cx| field.set_value(query.to_owned(), w, cx));
        self.match_pdf(cx);
    }
}
