use super::*;
use std::ops::Range;

pub(super) struct Sidebar {
    pub(super) count: u32,
    pub(super) outline: Option<outline::Outline>,
    pub(super) current: u32,
    pub(super) restore: std::cell::Cell<Option<vault::PdfListPosition>>,
    pub(super) row_height: std::cell::Cell<f32>,
    pub(super) visible: Range<usize>,
    pub(super) scroll: UniformListScrollHandle,
}

// Unlike the row renderer, a decoration receives only the true viewport,
// never the extra row GPUI builds to determine the item height.
struct Viewport(WeakEntity<Desk>, usize);
impl UniformListDecoration for Viewport {
    fn compute(
        &self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: Point<Pixels>,
        _: Pixels,
        _: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let _ = self.0.update(cx, |s, cx| {
            if s.pdf.sidebar_epoch == self.1
                && let Some(side) = &mut s.pdf.sidebar
                && side.visible != range
            {
                side.visible = range;
                cx.notify()
            }
        });
        div().into_any_element()
    }
}
impl Pdf {
    pub(super) fn renew_sidebar(&mut self) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        self.sidebar_epoch = NEXT.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn thumbnail_keys(&mut self, keys: &mut Vec<Key>) {
        let Some(t) = &self.active else { return };
        let count = self.get(t).map(|p| p.count);
        let Some(side) = &mut self.sidebar else {
            return;
        };
        if let Some(count) = count {
            side.count = count
        }
        if let Some(o) = &mut side.outline {
            o.follow(t.page);
            return;
        }
        if let Some(pos) = side.restore.get()
            && side.count > 0
        {
            if pos.page == t.page && pos.row < side.count {
                side.current = t.page;
            } else {
                side.restore.set(None);
            }
        }
        if t.page <= side.count && side.current != t.page {
            side.current = t.page;
            side.scroll
                .scroll_to_item(t.page as usize - 1, ScrollStrategy::Nearest)
        }
        let end = side.visible.end.min(side.count as usize);
        for i in side.visible.start..end {
            keys.push((t.path.clone(), i as u32 + 1, true));
        }
    }
    #[cfg(all(test, windows))]
    pub(crate) fn thumb_count(&self) -> usize {
        self.cache.keys().filter(|k| k.2).count()
    }
    #[cfg(all(test, windows))]
    pub(crate) fn thumb_size(&self, page: u32) -> Option<(u32, u32)> {
        let path = self.active.as_ref()?.path.clone();
        let p = self
            .cache
            .get(&(path, page, true))?
            .result
            .as_ref()
            .unwrap();
        Some((p.width, p.height))
    }
}
impl Desk {
    pub(super) fn goto_pdf_page(&mut self, page: u32, w: &mut Window, cx: &mut Context<Self>) {
        if self.pdf.active.as_ref().is_some_and(|t| t.page != page) {
            self.pdf.record_jump();
        }
        self.set_pdf_page(page, w, cx);
    }

    pub(super) fn set_pdf_page(&mut self, page: u32, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = &mut self.pdf.active {
            if page != t.page && self.pdf.region.is_some() {
                self.pdf.region = Some(Default::default());
            }
            let changed = t.page != page;
            t.page = page;
            if changed {
                self.pdf.reset_marks();
            }
            self.pdf.destination = None;
            self.pdf.arrival.set(None);
            self.pdf.width_anchor.set(None);
            self.pdf.entry = None;
            self.pdf.message.clear();
            self.pdf.scroll.set_offset(Default::default());
            self.view_focus.focus(w, cx);
            cx.notify()
        }
    }
    pub(super) fn pdf_link_item(owner: WeakEntity<Desk>, path: String, page: u32) -> PopupMenuItem {
        PopupMenuItem::new(format!("Копировать ссылку на страницу {page}")).on_click(
            move |_, _, cx| {
                let _ = owner.update(cx, |s, cx| {
                    if s.pdf.active.as_ref().is_some_and(|t| t.path == path) {
                        s.pdf.message = match s.pdf_page_link(&path, page) {
                            Ok(link) => {
                                cx.write_to_clipboard(ClipboardItem::new_string(link));
                                "Ссылка скопирована".into()
                            }
                            Err(e) => e,
                        };
                        cx.notify()
                    }
                });
            },
        )
    }

    pub(crate) fn pdf_page_link(&self, path: &str, page: u32) -> vault::Result<String> {
        self.pdf_fragment_link(path, &format!("#page={page}"))
    }

    pub(super) fn pdf_fragment_link(&self, path: &str, fragment: &str) -> vault::Result<String> {
        self.pdf_caption_link(path, fragment, None)
    }

    pub(super) fn pdf_caption_link(
        &self,
        path: &str,
        fragment: &str,
        caption: Option<&str>,
    ) -> vault::Result<String> {
        let format = self.workspace.links;
        if let Some(tab) = self.tabs.get(self.active) {
            self.v
                .new_link(&tab.n.path, path, fragment, caption, format)
        } else {
            self.v
                .clipboard_pdf_caption(path, fragment, format.markdown, caption)
        }
    }

    pub(super) fn toggle_pdf_sidebar(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.change_pdf_sidebar(None, w, cx)
    }

    pub(super) fn change_pdf_sidebar(
        &mut self,
        preferred_outline: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pdf.renew_sidebar();
        if self.pdf.sidebar.is_some() {
            self.pdf.remember_sidebar();
            self.pdf.sidebar = None;
        } else {
            let Some(t) = &self.pdf.active else { return };
            let count = self.pdf.get(t).map_or(0, |p| p.count);
            let page = t.page;
            let stamp = self.v.pdf_stamp(&t.path);
            self.pdf.check_sidebar_version(stamp);
            let mut side = Sidebar {
                restore: Default::default(),
                row_height: Default::default(),
                count,
                current: 0,
                outline: None,
                visible: 0..0,
                scroll: UniformListScrollHandle::new(),
            };
            side.prepare_thumbnails(page, self.pdf.sidebar_memory.as_ref());
            self.pdf.sidebar = Some(side);
            if preferred_outline
                .unwrap_or_else(|| self.pdf.sidebar_memory.as_ref().is_some_and(|s| s.outline))
            {
                self.switch_outline(w, cx);
            }
        }
        self.view_focus.focus(w, cx);
        cx.notify()
    }
    pub(super) fn pdf_sidebar(
        &self,
        side: &Sidebar,
        compact: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let hover = self.chrome_hover();
        let selected = self.panel_active();
        let lang = self.appearance.language;
        let width = if compact { 100. } else { 142. };
        if let Some(t) = &self.pdf.active {
            side.measure_thumbnails(width + 26., t.page);
        }
        let epoch = self.pdf.sidebar_epoch;
        let rows = uniform_list(
            "pdf-previews",
            side.count as usize,
            cx.processor(move |s, range: Range<usize>, _, cx| {
                let Some(t) = &s.pdf.active else {
                    return vec![];
                };
                range
                    .map(|index| {
                        let page = index as u32 + 1;
                        let active = t.page == page;
                        let key = (t.path.clone(), page, true);
                        let mut tile = div()
                            .id(("pdf-thumb", index))
                            .relative()
                            .w_full()
                            .h(px(width + 26.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .p_2()
                            .gap_1()
                            .cursor_pointer()
                            .when(active, |d| d.bg(selected))
                            .hover(move |d| d.bg(hover));
                        let image = match s.pdf.cache.get(&key).map(|p| &p.result) {
                            Some(Ok(p)) => img(p.image.clone())
                                .object_fit(ObjectFit::Contain)
                                .size_full()
                                .into_any_element(),
                            Some(Err(_)) => {
                                div().child(lang.text("Ошибка", "Error")).into_any_element()
                            }
                            None => div().child("…").into_any_element(),
                        };
                        #[cfg(all(test, windows))]
                        if page == 1 {
                            tile = tile.child(
                                canvas(
                                    |b, _, _| {
                                        crate::smoke::PDF_THUMB.with(|p| p.set(Some(b.center())))
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                        }
                        let path = t.path.clone();
                        let owner = cx.weak_entity();
                        tile = tile
                            .child(
                                div()
                                    .flex_1()
                                    .w_full()
                                    .min_h_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(image),
                            )
                            .child(div().text_xs().child(page.to_string()));
                        tile.on_click(cx.listener(move |s, _, w, cx| {
                            if s.pdf.sidebar_epoch == epoch {
                                s.goto_pdf_page(page, w, cx);
                            }
                        }))
                        .context_menu(move |menu, _, _| {
                            menu.item(Self::pdf_link_item(owner.clone(), path.clone(), page))
                        })
                    })
                    .collect()
            }),
        )
        .with_decoration(Viewport(cx.weak_entity(), epoch))
        .track_scroll(&side.scroll)
        .size_full();
        let outline = side.outline.is_some();
        let toggle = div()
            .id("switch-outline")
            .relative()
            .flex_none()
            .w_full()
            .text_center()
            .py_2()
            .text_xs()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child(if outline {
                lang.text("▥  Миниатюры", "▥  Thumbnails")
            } else {
                lang.text("☰  Оглавление", "☰  Outline")
            })
            .on_click(cx.listener(|s, _, w, cx| s.switch_outline(w, cx)));
        #[cfg(all(test, windows))]
        let toggle = toggle.child(
            canvas(
                |b, _, _| crate::smoke::PDF_OUTLINE.with(|p| p.set(Some(b.center()))),
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );
        let content = if let Some(o) = &side.outline {
            self.outline_rows(o, cx)
        } else {
            rows.into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(if outline {
                if compact { 144. } else { 215. }
            } else {
                width
            }))
            .h_full()
            .bg(self.panel())
            .text_color(self.normal_text())
            .border_r_1()
            .border_color(self.chrome_line())
            .overflow_hidden()
            .child(toggle)
            .when_some(
                side.outline
                    .as_ref()
                    .filter(|o| o.entries.iter().any(|e| e.depth > 0)),
                |d, o| d.child(self.outline_toolbar(o, cx)),
            )
            .child(div().flex_1().min_h_0().w_full().child(content))
    }
}
