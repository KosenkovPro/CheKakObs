use super::*;
use std::ops::Range;

pub(super) const ROW: f32 = 30.;

fn label(mark: &vault::PdfAnnotation, l: vault::UiLanguage) -> &'static str {
    match mark.kind.as_deref() {
        Some("Text") => l.text("Комментарий", "Comment"),
        Some("FreeText") => l.text("Текст", "Text"),
        Some("Highlight") => l.text("Выделение", "Highlight"),
        Some("Underline") => l.text("Подчёркивание", "Underline"),
        Some("StrikeOut") => l.text("Зачёркивание", "Strikeout"),
        Some("Squiggly") => l.text("Волнистая линия", "Squiggly underline"),
        Some("Ink") => l.text("Рисунок", "Ink"),
        Some("Stamp") => l.text("Штамп", "Stamp"),
        Some("Link") => l.text("Ссылка", "Link"),
        Some("Widget") => l.text("Поле", "Field"),
        Some("FileAttachment") => l.text("Вложение", "Attachment"),
        Some("Square" | "Circle" | "Line" | "Polygon" | "PolyLine") => l.text("Фигура", "Shape"),
        _ => l.text("Аннотация", "Annotation"),
    }
}

impl Pdf {
    // Wait for layout: selecting from the list can also close the search and region bars.
    pub(super) fn mark_destination(&self, mark: &vault::PdfAnnotation) -> impl IntoElement + use<> {
        let pending = self.reveal_mark.clone();
        let scroll = self.scroll.clone();
        let rect = mark.bounds;
        let first = mark.lines.first().copied().unwrap_or(rect);
        canvas(
            move |paper, w, _| {
                let view = scroll.bounds().size;
                if view.width <= px(0.) || view.height <= px(0.) || !pending.replace(false) {
                    return;
                }
                let max = scroll.max_offset();
                let current = scroll.offset();
                let axis =
                    |i: usize, extent: Pixels, viewport: Pixels, limit: Pixels, old: Pixels| {
                        let (mut lo, mut hi) = (extent * rect[i], extent * rect[i + 2]);
                        if hi - lo > viewport {
                            lo = extent * first[i];
                            hi = extent * first[i + 2];
                        }
                        let old = old.clamp(-limit, px(0.));
                        if lo + old >= px(0.) && hi + old <= viewport {
                            old
                        } else {
                            find::reveal_axis(lo, hi, viewport, limit)
                        }
                    };
                let next = point(
                    axis(0, paper.size.width, view.width, max.x, current.x),
                    axis(1, paper.size.height, view.height, max.y, current.y),
                );
                if next != current {
                    scroll.set_offset(next);
                    w.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    pub(super) fn reset_marks(&mut self) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        self.reveal_mark = Default::default();
        self.annotation_epoch = NEXT.fetch_add(1, Ordering::Relaxed);
        self.annotation_scroll = UniformListScrollHandle::new();
        self.annotation_page.set(None);
    }
}

fn hit_mark(marks: &[vault::PdfAnnotation], browse: bool, x: f32, y: f32) -> Option<&str> {
    marks
        .iter()
        .filter(|m| browse || m.target_page.is_some())
        .flat_map(|mark| {
            let boxes = if mark.lines.is_empty() {
                std::slice::from_ref(&mark.bounds)
            } else {
                &mark.lines
            };
            boxes.iter().filter_map(move |&[l, t, r, b]| {
                (l <= x && x <= r && t <= y && y <= b)
                    .then_some(((r - l) * (b - t), mark.id.as_str()))
            })
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

impl Pdf {
    pub(super) fn mark_source(&self, number: u32) -> Option<PdfTarget> {
        let active = self.active.as_ref()?;
        if number == active.page {
            return Some(active.clone());
        }
        if !self.continuous()
            || number < active.page
            || !self
                .visible_sheets(active)
                .0
                .iter()
                .any(|sheet| sheet["page"] == number)
        {
            return None;
        }
        let mut source = PdfTarget::new(active.path.clone());
        source.page = number;
        Some(source)
    }
}

impl Desk {
    pub(super) fn follow_pdf_link(
        &mut self,
        id: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let page = self.pdf.active.as_ref().map_or(0, |t| t.page);
        self.follow_pdf_link_on(page, id, w, cx)
    }

    pub(super) fn follow_pdf_link_on(
        &mut self,
        source: u32,
        id: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let l = self.appearance.language;
        let unavailable = l.text("Переход недоступен", "Link unavailable");
        let t = self.pdf.mark_source(source).ok_or(unavailable)?;
        let cached = self.pdf.cache.get(&key(&t)).ok_or(unavailable)?;
        if self.pdf.entry.is_some()
            || self.pdf.find.as_ref().is_some_and(|f| f.searching())
            || self.pdf.region.is_some()
        {
            return Err(unavailable.into());
        }
        let page = cached.result.as_ref().ok().ok_or(unavailable)?;
        let mark = page
            .annotations
            .iter()
            .find(|m| m.id == id)
            .ok_or(unavailable)?;
        let dest = mark
            .target_page
            .filter(|n| (1..=page.count).contains(n))
            .ok_or(unavailable)?;
        if cached.stamp.is_none() || self.v.pdf_stamp(&t.path) != cached.stamp {
            return Err(l
                .text(
                    "PDF изменился. Обновите страницу",
                    "PDF changed. Refresh the page",
                )
                .into());
        }
        self.goto_pdf_destination(dest, mark.target_view, cached.stamp, w, cx);
        Ok(())
    }
}

impl Pdf {
    pub(super) fn annotation_layer(
        &self,
        t: &PdfTarget,
        ratio: f32,
        cx: &Context<Desk>,
    ) -> impl IntoElement + use<> {
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let target = t.clone();
        let anchor = self.active.clone();
        let epoch = self.annotation_epoch;
        let browse = self.browse_annotations;
        let stamp = self.cache.get(&key(t)).and_then(|c| c.stamp);
        let page = t.page;
        let active = anchor.as_ref() == Some(t) && !browse;
        let begin = bounds.clone();
        let finish =
            move |s: &mut Desk, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Desk>| {
                if s.pdf.annotation_epoch == epoch
                    && s.pdf.active.as_ref().is_some_and(|t| t.page == page)
                    && let Some(f) = &mut s.pdf.find
                    && !f.searching()
                {
                    f.finish_direct(page, e.position);
                    cx.notify();
                }
            };
        div()
            .id(("pdf-mark-overlay", t.page as usize))
            .absolute()
            .inset_0()
            .child(region::layer(ratio, None, Some(bounds.clone())))
            .when(active, |d| {
                d.when_some(
                    self.find
                        .as_ref()
                        .filter(|f| !f.searching() && f.current(page).is_some()),
                    |d, f| d.child(f.overlay(page, ratio, self.scroll.clone(), cx)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        let fit = begin.get();
                        if s.pdf.annotation_epoch != epoch
                            || s.pdf.region.is_some()
                            || s.pdf.browse_annotations
                            || s.pdf.find.as_ref().is_some_and(|f| f.searching())
                            || fit.size.width <= px(0.)
                            || fit.size.height <= px(0.)
                            || !fit.contains(&e.position)
                        {
                            return;
                        }
                        let Some(t) = s.pdf.active.as_ref().filter(|t| t.page == page) else {
                            return;
                        };
                        if stamp != s.pdf.cache.get(&key(t)).and_then(|c| c.stamp) {
                            return;
                        }
                        let delta = e.position - fit.origin;
                        if s.pdf.get(t).is_some_and(|p| {
                            hit_mark(
                                &p.annotations,
                                false,
                                delta.x / fit.size.width,
                                delta.y / fit.size.height,
                            )
                            .is_some()
                        }) {
                            return;
                        }
                        s.start_pdf_drag(fit, e.position, w, cx);
                    }),
                )
                .on_mouse_up(MouseButton::Left, cx.listener(finish))
                .on_mouse_up_out(MouseButton::Left, cx.listener(finish))
            })
            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                if s.pdf.browse_annotations != browse
                    || stamp != s.pdf.cache.get(&key(&target)).and_then(|c| c.stamp)
                    || epoch != s.pdf.annotation_epoch
                    || s.pdf.active != anchor
                    || s.pdf.find.as_ref().is_some_and(|f| f.searching())
                    || s.pdf.region.is_some()
                {
                    return;
                }
                let fit = bounds.get();
                let pos = e.position();
                if fit.size.width <= px(0.) || fit.size.height <= px(0.) || !fit.contains(&pos) {
                    return;
                }
                let delta = pos - fit.origin;
                let Some(page) = s.pdf.get(&target) else {
                    return;
                };
                let Some(id) = hit_mark(
                    &page.annotations,
                    browse,
                    delta.x / fit.size.width,
                    delta.y / fit.size.height,
                )
                .map(str::to_owned) else {
                    return;
                };
                cx.stop_propagation();
                let result = if browse {
                    let reveal = anchor.as_ref().is_some_and(|a| a.page != target.page);
                    s.select_pdf_mark_on(target.page, &id, reveal, w, cx)
                } else {
                    s.follow_pdf_link_on(target.page, &id, w, cx)
                };
                if let Err(message) = result {
                    s.pdf.message = message;
                    cx.notify();
                }
            }))
    }
}

impl Desk {
    pub(super) fn annotation_bar(&self, t: &PdfTarget, cx: &Context<Self>) -> impl IntoElement {
        let l = self.appearance.language;
        let cached = self
            .pdf
            .cache
            .get(&key(t))
            .filter(|entry| entry.requested_geometry);
        let page = cached.and_then(|entry| entry.result.as_ref().ok());
        let marks = page.map_or(&[][..], |p| p.annotations.as_slice());
        let index = t
            .annotation()
            .and_then(|id| marks.iter().position(|a| a.id == id));
        let status = if cached.is_none() {
            l.text("Загрузка аннотаций…", "Loading annotations…").into()
        } else if page.is_none_or(|p| p.geometry.is_none()) {
            l.text("Аннотации недоступны", "Annotations unavailable")
                .into()
        } else if let Some(i) = index {
            format!(
                "{} {} / {} · {}",
                l.text("Аннотация", "Annotation"),
                i + 1,
                marks.len(),
                marks[i].id
            )
        } else if t.annotation().is_some() {
            l.text(
                "Аннотация не найдена на странице",
                "Annotation not found on this page",
            )
            .into()
        } else if marks.is_empty() {
            l.text(
                "На странице нет доступных аннотаций",
                "No available annotations on this page",
            )
            .into()
        } else {
            format!(
                "{} · {}",
                l.text("Аннотаций на странице", "Annotations on page"),
                marks.len()
            )
        };
        let hover = self.chrome_hover();
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .flex_wrap()
            .gap_1()
            .px_3()
            .py_1()
            .child(div().flex_1().min_w_0().truncate().child(status));
        if let Some(mark) = index.map(|i| &marks[i])
            && let Some(number) = mark.target_page
        {
            let target = t.clone();
            let id = mark.id.clone();
            let stamp = cached.and_then(|c| c.stamp);
            let epoch = self.pdf.annotation_epoch;
            let name = l.text("Перейти на страницу", "Go to page");
            bar = bar.child(
                div()
                    .id("pdf-follow-link")
                    .role(Role::Button)
                    .aria_label(name)
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .child(format!("{name} {number}"))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.pdf.active.as_ref() == Some(&target)
                            && s.pdf.browse_annotations
                            && epoch == s.pdf.annotation_epoch
                            && stamp == s.pdf.cache.get(&key(&target)).and_then(|c| c.stamp)
                            && let Err(message) = s.follow_pdf_link(&id, w, cx)
                        {
                            s.pdf.message = message;
                            cx.notify();
                        }
                    })),
            );
        }
        let copy_label = if index.is_some_and(|i| marks[i].is_direct()) {
            l.text("Копировать ссылку на область", "Copy region link")
        } else {
            l.text("Копировать ссылку", "Copy link")
        };
        for (command, text, name, enabled) in [
            (
                "previous-mark",
                "‹",
                l.text("Предыдущая аннотация", "Previous annotation"),
                !marks.is_empty(),
            ),
            (
                "next-mark",
                "›",
                l.text("Следующая аннотация", "Next annotation"),
                !marks.is_empty(),
            ),
            ("copy-mark", copy_label, copy_label, index.is_some()),
            (
                "annotation-uri",
                "URI",
                l.text("Скопировать URI аннотации", "Copy annotation URI"),
                index.is_some(),
            ),
            (
                "annotations",
                "×",
                l.text("Скрыть аннотации", "Hide annotations"),
                true,
            ),
        ] {
            let target = t.clone();
            bar = bar.child(
                div()
                    .id(command)
                    .role(Role::Button)
                    .aria_label(name)
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .child(text)
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(name).build(w, cx))
                    .when(!enabled, |d| d.opacity(0.45))
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(move |d| d.bg(hover))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.pdf.active.as_ref() == Some(&target)
                                    && s.pdf.browse_annotations
                                {
                                    s.pdf_key(command, w, cx);
                                }
                            }))
                    }),
            );
        }
        let mut panel = div()
            .flex_none()
            .flex()
            .flex_col()
            .text_sm()
            .bg(self.panel())
            .text_color(self.normal_text())
            .border_b_1()
            .border_color(self.chrome_line())
            .child(bar);
        if !marks.is_empty() {
            if self.pdf.annotation_page.replace(Some(t.page)) != Some(t.page) {
                self.pdf
                    .annotation_scroll
                    .scroll_to_item_strict(index.unwrap_or(0), ScrollStrategy::Top);
            }
            panel = panel.child(
                uniform_list(
                    "pdf-annotations",
                    marks.len(),
                    cx.processor(move |s, range: Range<usize>, _, cx| {
                        let Some(t) = s.pdf.active.as_ref() else {
                            return vec![];
                        };
                        let Some(p) = s.pdf.get(t) else { return vec![] };
                        range
                            .filter_map(|i| {
                                let mark = p.annotations.get(i)?;
                                let title = label(mark, l);
                                let text = mark
                                    .target_page
                                    .map(|n| format!("→ {} {n}", l.text("стр.", "p.")))
                                    .unwrap_or_else(|| {
                                        mark.comment.as_deref().unwrap_or(&mark.id).to_owned()
                                    });
                                let tip = format!("{title} · {}  {text}", mark.id);
                                let target = t.clone();
                                let id = mark.id.clone();
                                let epoch = s.pdf.annotation_epoch;
                                let selected = t.annotation() == Some(id.as_str());
                                let line = div()
                                    .id(("pdf-mark", i))
                                    .role(Role::Button)
                                    .aria_label(tip.clone())
                                    .h(px(ROW))
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .cursor_pointer()
                                    .when(selected, |d| d.bg(s.panel_active()))
                                    .hover(move |d| d.bg(hover))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(s.muted_text())
                                            .child((i + 1).to_string()),
                                    )
                                    .child(
                                        div()
                                            .size(px(10.))
                                            .flex_none()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(s.chrome_line())
                                            .bg(mark
                                                .color
                                                .map(rgb)
                                                .unwrap_or_else(|| s.muted_text())),
                                    )
                                    .child(div().text_xs().text_color(s.muted_text()).child(title))
                                    .child(div().flex_1().min_w_0().truncate().child(text))
                                    .tooltip(move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(tip.clone())
                                            .build(w, cx)
                                    })
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        if s.pdf.browse_annotations
                                            && epoch == s.pdf.annotation_epoch
                                            && s.pdf.active.as_ref() == Some(&target)
                                            && let Err(message) =
                                                s.select_pdf_mark(&id, true, w, cx)
                                        {
                                            s.pdf.message = message;
                                            cx.notify();
                                        }
                                    }));
                                Some(line)
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.pdf.annotation_scroll)
                .h(px(ROW * marks.len().min(3) as f32))
                .w_full(),
            );
        }
        panel
    }

    pub(super) fn select_pdf_mark(
        &mut self,
        id: &str,
        reveal: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let page = self.pdf.active.as_ref().map_or(0, |t| t.page);
        self.select_pdf_mark_on(page, id, reveal, w, cx)
    }

    pub(super) fn select_pdf_mark_on(
        &mut self,
        source: u32,
        id: &str,
        reveal: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let l = self.appearance.language;
        if self.pdf.entry.is_some()
            || self
                .pdf
                .find
                .as_ref()
                .is_some_and(|f| f.input.read(cx).is_composing())
        {
            return Err(l.text("Завершите ввод", "Finish current input").into());
        }
        let unavailable = l.text("Аннотация недоступна", "Annotation unavailable");
        let t = self.pdf.mark_source(source).ok_or(unavailable)?;
        let cached = self.pdf.cache.get(&key(&t)).ok_or(unavailable)?;
        if cached.stamp.is_none() || self.v.pdf_stamp(&t.path) != cached.stamp {
            return Err(l
                .text(
                    "PDF изменился. Обновите страницу",
                    "PDF changed. Refresh the page",
                )
                .into());
        }
        let index = cached
            .result
            .as_ref()
            .ok()
            .and_then(|p| p.annotations.iter().position(|m| m.id == id))
            .ok_or(unavailable)?;
        let mut target = PdfTarget::new(t.path.clone());
        target.page = t.page;
        target.annotation = Some((t.page, id.to_owned()));
        if let Some(tab) = self
            .pdf
            .tabs
            .iter_mut()
            .find(|tab| tab.active && tab.path == target.path)
        {
            tab.link = vault::PdfLink::capture(&target, cached.stamp);
        }
        if self.pdf.active.as_ref() != Some(&target)
            || self.pdf.find.is_some()
            || self.pdf.region.is_some()
        {
            self.pdf.record_jump();
        }
        if self.pdf.active.as_ref().is_some_and(|a| a.page != source) {
            self.set_pdf_page(source, w, cx);
        } else {
            // A pending internal destination must not move this newly selected mark.
            self.pdf.destination = None;
            self.pdf.arrival.set(None);
        }
        self.pdf.active = Some(target);
        self.pdf.find = None;
        self.pdf.region = None;
        self.pdf.message.clear();
        self.pdf.reveal_mark.set(reveal && self.pdf.zoom > 0);
        self.pdf
            .annotation_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
        self.view_focus.focus(w, cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn annotation_action(
        &mut self,
        command: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.pdf.active.as_ref() else {
            return;
        };
        let Some(page) = self.pdf.get(t) else { return };
        let marks = &page.annotations;
        if marks.is_empty() {
            return;
        }
        let current = t
            .annotation()
            .and_then(|id| marks.iter().position(|a| a.id == id));
        if command == "copy-mark" {
            self.pdf.message = match self.pdf_copy("annotation-link") {
                Ok(link) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(link));
                    self.appearance
                        .language
                        .text("Ссылка скопирована", "Link copied")
                        .into()
                }
                Err(e) => e,
            };
            self.view_focus.focus(w, cx);
        } else {
            let next = if command == "next-mark" {
                current.map_or(0, |i| (i + 1) % marks.len())
            } else {
                (current.unwrap_or(0) + marks.len() - 1) % marks.len()
            };
            let id = marks[next].id.clone();
            if let Err(message) = self.select_pdf_mark(&id, true, w, cx) {
                self.pdf.message = message;
                self.pdf_pages(true, cx);
            }
        }
        cx.notify();
    }
}
