use super::*;
use std::{cell::Cell, ops::Range, rc::Rc};
use vault::{PdfHit, PdfText};
mod options;
mod results;
pub(crate) use options::SearchOptions;

#[derive(Copy, Clone, PartialEq)]
struct Geometry {
    page: u32,
    paper: Size<Pixels>,
    viewport: Size<Pixels>,
}

// Prefer the centre of a short hit. For a line wider than the viewport
// leave its beginning visible and a margin for the preceding characters.
pub(super) fn reveal_axis(edge: Pixels, end: Pixels, viewport: Pixels, limit: Pixels) -> Pixels {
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
    results_open: bool,
    results_start: usize,
    highlight_all: bool,
    revision: u64,
    pub(crate) input: Entity<InputState>,
    pages: Arc<Vec<PdfText>>,
    stamp: Stamp,
    pub(crate) error: Option<String>,
    pub(crate) hits: Vec<PdfHit>,
    index: usize,
    resume_hit: Option<(u32, usize)>,
    anchor: Option<Range<usize>>,
    selected: Option<PdfHit>,
    pub(super) manual: Option<vault::PdfTextSelection>,
    imported_color: Option<u32>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    shown: Rc<Cell<Option<Geometry>>>,
    anchored_zoom: Rc<Cell<bool>>,
    pub(crate) pending: bool,
    _events: Subscription,
    _request: Arc<()>,
    match_request: Arc<()>,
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
        self.results_start = self.index / results::ROWS * results::ROWS;
        t.page = self.hits[self.index].page;
        self.shown.set(None);
        self.selected = None;
        self.manual = None;
        self.anchor = None;
    }
    pub(super) fn current(&self, page: u32) -> Option<&PdfHit> {
        self.selected
            .as_ref()
            .or_else(|| self.hits.get(self.index))
            .filter(|h| h.page == page)
    }
    pub(super) fn selection_points(&self, page: u32) -> Option<[u32; 4]> {
        if self.pending || self.anchor.is_some() {
            return None;
        }
        let hit = self.current(page)?;
        self.pages
            .get(page.checked_sub(1)? as usize)?
            .selection_points(hit.range.clone())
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
    pub(super) fn selection_page(&self) -> Option<u32> {
        self.selected
            .as_ref()
            .filter(|_| self.anchor.is_none())
            .map(|hit| hit.page)
    }

    pub(super) fn selection_action(&mut self, target: &mut PdfTarget, clear: bool) {
        let Some(page) = self.selection_page() else {
            return;
        };
        if clear {
            self.selected = None;
            self.imported_color = None;
            self.manual = None;
            target.selection = None;
        } else {
            target.page = page;
        }
        self.shown.set(None);
    }

    fn finish_drag(&mut self) {
        if self.anchor.take().is_none() {
            return;
        }
        self.manual = self.selected.as_ref().and_then(|hit| {
            let layer = self.pages.get(hit.page as usize - 1)?;
            vault::PdfTextSelection::capture(hit, layer, self.stamp)
        });
    }

    fn drag(&mut self, page: u32, pos: Point<Pixels>, start: bool) {
        if self.pages.is_empty() {
            return;
        }
        if start {
            self.revision += 1;
            self.match_request = Arc::new(());
            self.resume_hit = None;
            self.pending = false;
            self.manual = None;
            self.anchor = None;
            self.selected = None;
            self.imported_color = None;
        }
        let b = self.bounds.get();
        if b.size.width <= px(0.) || b.size.height <= px(0.) || !b.contains(&pos) {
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
    pub(super) fn keep_zoom_anchor(&self) {
        self.anchored_zoom.set(true);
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
        let anchored = self.anchored_zoom.clone();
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
        let id = self.input.entity_id();
        let finish =
            move |s: &mut Desk, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Desk>| {
                if let Some(f) = &mut s.pdf.find
                    && f.input.entity_id() == id
                    && f.anchor.is_some()
                {
                    if s.pdf.active.as_ref().is_some_and(|t| t.page == page)
                        && f.selected.as_ref().is_some_and(|hit| hit.page == page)
                    {
                        // Mouse move events may be coalesced before the release.
                        f.drag(page, e.position, false);
                        f.finish_drag();
                    } else {
                        f.anchor = None;
                        f.selected = None;
                    }
                    cx.notify();
                }
            };
        div()
            .absolute()
            .inset_0()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    if s.pdf.active.as_ref().is_some_and(|t| t.page == page)
                        && let Some(f) = &mut s.pdf.find
                        && f.input.entity_id() == id
                    {
                        s.view_focus.focus(w, cx);
                        f.drag(page, e.position, true);
                        cx.notify()
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if e.dragging()
                    && s.pdf.active.as_ref().is_some_and(|t| t.page == page)
                    && let Some(f) = &mut s.pdf.find
                    && f.input.entity_id() == id
                    && f.anchor.is_some()
                    && f.selected.as_ref().is_some_and(|hit| hit.page == page)
                {
                    f.drag(page, e.position, false);
                    cx.notify()
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(finish))
            .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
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
                        let previous = shown.replace(Some(geometry));
                        let keep =
                            anchored.replace(false) && previous.is_some_and(|g| g.page == page);
                        if !keep
                            && previous != Some(geometry)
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
        self.open_text_layer(None, None, w, cx)
    }
    pub(super) fn open_text_layer(
        &mut self,
        imported: Option<(u32, [u32; 4])>,
        manual: Option<vault::PdfTextSelection>,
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
        let placeholder = self.appearance.language.text("Найти в PDF", "Find in PDF");
        let input = cx.new(|cx| InputState::new(w, cx).placeholder(placeholder));
        let events = cx.subscribe(
            &input,
            |s, field, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change)
                    && s.pdf.find.as_ref().is_some_and(|f| f.input == field)
                {
                    s.match_pdf(cx)
                }
            },
        );
        if imported.is_none() && manual.is_none() {
            input.update(cx, |i, cx| i.focus(w, cx));
        }
        self.pdf.message.clear();
        let request = Arc::new(());
        let work = Arc::downgrade(&request);
        self.pdf.find = Some(Find {
            _request: request,
            match_request: Arc::new(()),
            input: input.clone(),
            options: Default::default(),
            expanded: false,
            results_open: false,
            results_start: 0,
            highlight_all: true,
            revision: 0,
            pages: Default::default(),
            stamp: None,
            error: None,
            hits: vec![],
            index: 0,
            resume_hit: None,
            anchor: None,
            selected: None,
            manual,
            imported_color: None,
            bounds: Default::default(),
            shown: Default::default(),
            anchored_zoom: Default::default(),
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
                        if let Some(saved) = &f.manual
                            && f.revision == 0
                            && input.read(cx).value().is_empty()
                        {
                            f.selected = saved.restore(&f.pages, stamp);
                            if f.selected.is_none() {
                                f.manual = None;
                                s.pdf.message =
                                    "Текст PDF изменился. Выделение не восстановлено".into();
                            }
                        } else if let Some((page, points)) = imported
                            && f.revision == 0
                            && s.pdf
                                .active
                                .as_ref()
                                .is_some_and(|t| t.selection == Some((page, points)))
                            && s.pdf
                                .tabs
                                .iter()
                                .find(|t| t.active)
                                .and_then(|t| t.link.as_ref())
                                .is_some_and(|link| link.matches(stamp))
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
        self.refresh_pdf_matches(false, cx);
    }

    fn refresh_pdf_matches(&mut self, keep_hit: bool, cx: &mut Context<Self>) {
        let Some(f) = &mut self.pdf.find else { return };
        if keep_hit {
            if let Some(hit) = f.hits.get(f.index) {
                f.resume_hit = Some((hit.page, hit.range.start));
            }
        } else {
            f.resume_hit = None;
        }
        f.selected = None;
        f.manual = None;
        f.anchor = None;
        f.revision += 1;
        f.match_request = Arc::new(());
        let request = Arc::downgrade(&f.match_request);
        let revision = f.revision;
        let options = f.options;
        f.hits.clear();
        f.results_start = 0;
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
            let Some(hits) =
                cx.background_executor()
                    .spawn(async move {
                        options.matches_until(&pages, &q, || request.strong_count() == 0)
                    })
                    .await
            else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                if let Some(f) = &mut s.pdf.find
                    && f.input == input
                    && f.revision == revision
                    && input.read(cx).value() == query
                    && let Some(t) = &mut s.pdf.active
                {
                    f.index = options::resume_index(&hits, f.resume_hit.take());
                    f.hits = hits;
                    f.pending = false;
                    let page = t.page;
                    f.select(t, 0);
                    if page != t.page {
                        s.pdf.arrival.set(None);
                        s.pdf.width_anchor.set(None);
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
        if f.input.read(cx).is_composing() || f.anchor.is_some() {
            return;
        }
        let mut options = f.search_options();
        let flag = match filter {
            Filter::Case => &mut options.search.case_sensitive,
            Filter::Settings => &mut options.expanded,
            Filter::Whole => &mut options.search.whole_words,
            Filter::Marks => &mut options.search.diacritics,
            Filter::All => &mut options.highlight_all,
        };
        *flag = !*flag;
        f.input.update(cx, |i, cx| i.focus(w, cx));
        self.apply_pdf_options(options, cx);
    }
    pub(super) fn find_bar(&self, f: &Find, compact: bool, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let status = if let Some(e) = &f.error {
            e.clone()
        } else if f.pending {
            lang.text("Поиск…", "Searching…").into()
        } else if f.selection_page().is_some() {
            String::new()
        } else if f.hits.is_empty() {
            if f.input.read(cx).value().trim().is_empty() {
                lang.text("Выделите текст мышью", "Drag to select text")
                    .into()
            } else {
                lang.text("Нет совпадений", "No matches").into()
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
            let owner = f.input.entity_id();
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
                .on_click(cx.listener(move |s, _, w, cx| {
                    if s.pdf
                        .find
                        .as_ref()
                        .is_some_and(|f| f.input.entity_id() == owner)
                    {
                        s.toggle_pdf_filter(filter, w, cx);
                    }
                }));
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
                lang.text("Учитывать регистр", "Match case"),
                f.options.case_sensitive,
            ))
            .child(button(
                Filter::Settings,
                "⚙",
                lang.text("Параметры поиска", "Search options"),
                f.expanded || f.options.whole_words || f.options.diacritics || !f.highlight_all,
            ));
        if !f.hits.is_empty() {
            bar = bar.child(self.pdf_results_toggle(f, cx));
        }
        if let Some(page) = f.selection_page() {
            for (action, label) in [
                (
                    "reveal-selection",
                    format!(
                        "{} {page}",
                        lang.text("К выделению · стр.", "Show selection · p.")
                    ),
                ),
                (
                    "clear-selection",
                    lang.text("Снять выделение", "Clear selection").to_owned(),
                ),
            ] {
                bar = bar.child(
                    div()
                        .id(action)
                        .flex_none()
                        .cursor_pointer()
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .rounded_sm()
                        .px_2()
                        .py_1()
                        .hover(|d| d.bg(rgb(0x454451)))
                        .child(label)
                        .on_click(cx.listener(move |s, _, w, cx| s.pdf_key(action, w, cx))),
                );
            }
        }
        for (i, (action, label)) in [
            ("prev-hit", "↑"),
            ("next-hit", "↓"),
            ("copy-text", lang.text("Копировать", "Copy")),
            ("page-text", lang.text("Вся страница", "Copy page text")),
            ("quote", lang.text("Цитата", "Quote")),
            (
                "selection-link",
                lang.text("Ссылка на текст", "Link to selection"),
            ),
            (
                "selection-embed",
                lang.text("Вложить выделение", "Embed selection"),
            ),
            ("area", lang.text("Ссылка на область", "Link to region")),
            ("close-find", "×"),
        ]
        .into_iter()
        .enumerate()
        {
            let enabled = self.pdf_command_enabled(action);
            bar = bar.child(
                div()
                    .id(("pdf-find", i))
                    .when(!enabled, |d| d.opacity(0.45))
                    .cursor_pointer()
                    .flex_none()
                    .px(if compact { px(5.) } else { px(8.) })
                    .py_1()
                    .rounded_sm()
                    .hover(|d| d.bg(rgb(0x454451)))
                    .role(Role::Button)
                    .aria_label(label)
                    .when(action.starts_with("selection-"), |d| d.tooltip(move |w,cx| {
                        gpui_component::tooltip::Tooltip::new(lang.text("Скопировать ссылку с выделением. В других программах границы текста могут отличаться.", "Copy a link to this selection. Text boundaries may differ in other apps.")).build(w,cx)
                    }))
                    .child(label)
                    .when(enabled, |d| d.on_click(cx.listener(move |s, _, w, cx| s.pdf_key(action, w, cx)))),
            )
        }
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(bar)
            .when(f.results_open && !f.hits.is_empty(), |d| {
                d.child(self.pdf_results_panel(f, cx))
            })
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
                            lang.text("Слово целиком", "Whole words"),
                            lang.text("Искать только целые слова", "Match whole words only"),
                            f.options.whole_words,
                        ))
                        .child(button(
                            Filter::Marks,
                            lang.text("Диакритика", "Diacritics"),
                            lang.text("Учитывать диакритические знаки", "Match diacritics"),
                            f.options.diacritics,
                        ))
                        .child(button(
                            Filter::All,
                            lang.text("Выделить все", "Highlight all"),
                            lang.text("Подсветить все совпадения", "Highlight all matches"),
                            f.highlight_all,
                        )),
                )
            })
    }
}

impl Find {
    pub(super) fn has_page_text(&self, page: u32) -> bool {
        self.stamp.is_some()
            && self
                .pages
                .get(page.saturating_sub(1) as usize)
                .is_some_and(|p| !p.text.trim().is_empty())
    }
    pub(super) fn page_text(&self, path: &str, page: u32) -> Result<(&str, String), &'static str> {
        let stamp = self.stamp.ok_or("Wait for the PDF text layer")?;
        let layer = self
            .pages
            .get(page as usize - 1)
            .ok_or("PDF page unavailable")?;
        let token =
            crate::mcp_session::digest_hex(&format!("{path}\0{page}\0{stamp:?}\0{}", layer.text));
        Ok((&layer.text, token))
    }

    pub(super) fn select_text(
        &mut self,
        path: &str,
        page: u32,
        token: &str,
        start: usize,
        end: usize,
    ) -> Result<(), &'static str> {
        if self.pending || self.anchor.is_some() {
            return Err("Finish search or mouse selection first");
        }
        let (text, expected) = self.page_text(path, page)?;
        if token != expected {
            return Err("PDF text changed. Refresh desktop_pdf_text with format page-text");
        }
        if start >= end || end > text.len() {
            return Err("Invalid PDF character range");
        }
        let mut offsets = text
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()));
        let left = offsets.nth(start).ok_or("Start beyond PDF text")?;
        let right = offsets.nth(end - start - 1).ok_or("End beyond PDF text")?;
        let hit = PdfHit {
            page,
            range: left..right,
        };
        let layer = &self.pages[page as usize - 1];
        let saved = vault::PdfTextSelection::capture(&hit, layer, self.stamp)
            .ok_or("Choose visible PDF text")?;
        self.manual = Some(saved);
        self.selected = Some(hit);
        self.imported_color = None;
        self.shown.set(None);
        Ok(())
    }

    pub(super) fn mcp_state(&self, target: &PdfTarget, cx: &App) -> serde_json::Value {
        let page = target.page;
        let query = self.input.read(cx).value();
        let selection = self.current(page).and_then(|hit| {
            let text = &self.pages.get(page as usize - 1)?.text;
            let start = text.get(..hit.range.start)?.chars().count();
            let end = start + text.get(hit.range.clone())?.chars().count();
            let kind = if self.selected.is_none() {
                "search"
            } else if self.anchor.is_some() {
                "drag"
            } else if self.manual.is_some() {
                "manual"
            } else {
                "link"
            };
            Some(serde_json::json!({"kind":kind,"start":start,"end":end,"linkPoints":self.selection_points(page)}))
        });
        serde_json::json!({"selection":selection,"selectionPage":self.selection_page(),"query":query.chars().take(512).collect::<String>(),"queryTruncated":query.chars().nth(512).is_some(),
            "pending":self.pending,"error":self.error,"matches":self.hits.len(),"resultsOpen":self.results_open && !self.hits.is_empty(),"resultsOffset":self.results_start,"resultsPageSize":results::ROWS,"index":self.hits.get(self.index).map(|_|self.index),
            "hasSelection":self.text(page).is_some(),"caseSensitive":self.options.case_sensitive,"wholeWords":self.options.whole_words,
            "diacritics":self.options.diacritics,"highlightAll":self.highlight_all,
            "expanded":self.expanded,"optionsToken":self.options_token(target, cx)})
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
