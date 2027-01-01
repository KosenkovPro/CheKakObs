use super::*;
use std::collections::BTreeSet;
use vault::PdfSection;

#[derive(Default)]
pub(super) struct Outline {
    request: Arc<()>,
    pub(super) loading: bool,
    pub(super) viewport: std::rc::Rc<std::cell::Cell<Option<[usize; 2]>>>,
    pub(super) stamp: Stamp,
    pub(super) entries: Vec<PdfSection>,
    pub(super) visible: Vec<usize>,
    pub(super) collapsed: BTreeSet<usize>,
    pub(super) current: Option<usize>,
    pub(super) message: String,
    pub(super) scroll: UniformListScrollHandle,
}
impl Outline {
    pub(super) fn stale(&self, stamp: Stamp) -> bool {
        self.stamp.is_some() && self.stamp != stamp
    }
    pub(super) fn branch(&self, i: usize) -> bool {
        i < self.entries.len()
            && self
                .entries
                .get(i + 1)
                .is_some_and(|next| next.depth > self.entries[i].depth)
    }
    pub(super) fn rebuild(&mut self) {
        self.viewport.set(None);
        self.visible.clear();
        let mut hidden = None;
        for (i, entry) in self.entries.iter().enumerate() {
            if hidden.is_some_and(|depth| entry.depth > depth) {
                continue;
            }
            hidden = self.collapsed.contains(&i).then_some(entry.depth);
            self.visible.push(i)
        }
    }
    pub(super) fn current_section(&self, page: u32) -> Option<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.page.filter(|&p| p <= page).map(|p| (p, i)))
            .max()
            .map(|(_, i)| i)
    }
    pub(super) fn follow(&mut self, page: u32) {
        let index = self.current_section(page);
        if index == self.current {
            return;
        }
        self.current = index;
        if let Some(i) = index {
            self.reveal(i);
        }
    }

    pub(super) fn reveal(&mut self, i: usize) -> bool {
        let Some(entry) = self.entries.get(i) else {
            return false;
        };
        if self.visible.binary_search(&i).is_err() {
            let mut depth = entry.depth;
            for j in (0..i).rev() {
                if self.entries[j].depth < depth {
                    depth = self.entries[j].depth;
                    self.collapsed.remove(&j);
                    if depth == 0 {
                        break;
                    }
                }
            }
            self.rebuild();
        }
        let Ok(row) = self.visible.binary_search(&i) else {
            return false;
        };
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        true
    }

    pub(super) fn fold(&mut self, index: Option<usize>, collapse: bool) -> bool {
        if let Some(i) = index {
            if !self.branch(i) {
                return false;
            }
            if collapse {
                self.collapsed.insert(i);
            } else {
                self.collapsed.remove(&i);
            }
        } else if collapse {
            self.collapsed = (0..self.entries.len())
                .filter(|&i| self.branch(i))
                .collect();
        } else {
            self.collapsed.clear();
        }
        self.rebuild();
        true
    }
}

struct Viewport(std::rc::Rc<std::cell::Cell<Option<[usize; 2]>>>);
impl UniformListDecoration for Viewport {
    fn compute(
        &self,
        range: std::ops::Range<usize>,
        _: Bounds<Pixels>,
        _: Point<Pixels>,
        _: Pixels,
        _: usize,
        _: &mut Window,
        _: &mut App,
    ) -> AnyElement {
        self.0.set(Some([range.start, range.end]));
        div().into_any_element()
    }
}
fn load(
    v: &Vault,
    path: &str,
    cancel: impl Fn() -> bool,
) -> vault::Result<(Vec<PdfSection>, Stamp, u32)> {
    let stamp = v.pdf_stamp(path);
    let (body, count) = isolated_until(&v.pdf_bytes(path)?, 0, &["--pdf-outline-stdio"], cancel)?;
    if stamp.is_none() || stamp != v.pdf_stamp(path) {
        return Err("Документ изменился".into());
    }
    let entries = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    Ok((entries, stamp, count))
}
impl Desk {
    #[cfg(all(test, windows))]
    pub(crate) fn outline_state(&self) -> Option<(usize, Option<usize>, &str)> {
        let o = self.pdf.sidebar.as_ref()?.outline.as_ref()?;
        Some((o.visible.len(), o.current, &o.message))
    }
    pub(super) fn switch_outline(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let was_outline = self
            .pdf
            .sidebar
            .as_ref()
            .is_some_and(|s| s.outline.is_some());
        self.pdf.remember_sidebar();
        self.pdf.renew_sidebar();
        let Some(t) = &self.pdf.active else { return };
        self.pdf.check_sidebar_version(self.v.pdf_stamp(&t.path));
        let Some(side) = self.pdf.sidebar.as_mut() else {
            return;
        };
        let Some(t) = &self.pdf.active else { return };
        self.view_focus.focus(w, cx);
        cx.notify();
        side.prepare_thumbnails(t.page, self.pdf.sidebar_memory.as_ref());
        if was_outline {
            return;
        }
        if let Some(mut cached) = self.pdf.parked_outline.take()
            && self
                .pdf
                .sidebar_memory
                .as_ref()
                .is_some_and(|s| s.matches(cached.stamp))
        {
            cached.restore_state(self.pdf.sidebar_memory.as_ref(), t.page);
            side.outline = Some(cached);
            return;
        }
        let path = t.path.clone();
        let outline = Outline {
            loading: true,
            message: self
                .appearance
                .language
                .text("Загрузка…", "Loading…")
                .into(),
            ..Default::default()
        };
        let request = Arc::downgrade(&outline.request);
        let work = request.clone();
        side.outline = Some(outline);
        let vault = self.v.clone();
        let task = cx
            .background_executor()
            .spawn(async move { load(&vault, &path, || work.strong_count() == 0) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(side) = &mut s.pdf.sidebar else {
                    return;
                };
                let Some(o) = &mut side.outline else { return };
                if !request.ptr_eq(&Arc::downgrade(&o.request)) {
                    return;
                }
                o.loading = false;
                let lang = s.appearance.language;
                match result {
                    Ok((_, stamp, _))
                        if s.pdf
                            .sidebar_memory
                            .as_ref()
                            .is_some_and(|saved| !saved.matches(stamp))
                            || s.pdf
                                .active
                                .as_ref()
                                .is_none_or(|t| s.v.pdf_stamp(&t.path) != stamp) =>
                    {
                        o.message = lang
                            .text(
                                "Документ изменился. Откройте панель снова",
                                "Document changed. Reopen the sidebar",
                            )
                            .into();
                    }
                    Ok((entries, stamp, count)) if side.count == 0 || side.count == count => {
                        side.count = count;
                        o.stamp = stamp;
                        o.entries = entries;
                        o.message = if o.entries.is_empty() {
                            lang.text("В документе нет оглавления", "No outline in this document")
                                .into()
                        } else {
                            String::new()
                        };
                        if let Some(t) = &s.pdf.active {
                            o.restore_state(s.pdf.sidebar_memory.as_ref(), t.page);
                        }
                    }
                    Ok(_) => {
                        o.message = lang
                            .text("Не совпадает количество страниц", "Page count changed")
                            .into()
                    }
                    Err(e) => o.message = e,
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn outline_toolbar(&self, o: &Outline, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let hover = self.chrome_hover();
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .px_1()
            .gap_1()
            .border_b_1()
            .border_color(self.chrome_line());
        for (collapse, title) in [
            (true, lang.text("Свернуть всё", "Collapse all")),
            (false, lang.text("Развернуть всё", "Expand all")),
        ] {
            let request = Arc::downgrade(&o.request);
            row = row.child(
                div()
                    .id(if collapse {
                        "pdf-collapse-all"
                    } else {
                        "pdf-expand-all"
                    })
                    .role(Role::Button)
                    .aria_label(title)
                    .cursor_pointer()
                    .rounded_sm()
                    .p_1()
                    .hover(move |d| d.bg(hover))
                    .child(self.glyph(
                        if collapse {
                            Icon::ChevronRight
                        } else {
                            Icon::ChevronDown
                        },
                        16.,
                    ))
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title).build(w, cx))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(o) = s
                            .pdf
                            .sidebar
                            .as_mut()
                            .and_then(|side| side.outline.as_mut())
                            && request.ptr_eq(&Arc::downgrade(&o.request))
                        {
                            o.fold(None, collapse);
                            cx.notify();
                        }
                    })),
            );
        }
        row
    }
    pub(super) fn outline_rows(&self, o: &Outline, cx: &Context<Self>) -> AnyElement {
        if !o.message.is_empty() {
            return div()
                .p_2()
                .text_sm()
                .child(o.message.clone())
                .into_any_element();
        }
        uniform_list(
            "pdf-outline",
            o.visible.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                let Some(o) = s.pdf.sidebar.as_ref().and_then(|b| b.outline.as_ref()) else {
                    return vec![];
                };
                let Some(t) = &s.pdf.active else {
                    return vec![];
                };
                range
                    .filter_map(|row| {
                        let epoch = s.pdf.sidebar_epoch;
                        let &i = o.visible.get(row)?;
                        let item = &o.entries[i];
                        let label = item.title.clone();
                        let hover = s.chrome_hover();
                        let selected = s.panel_active();
                        let mut line = div()
                            .id(("section", i))
                            .relative()
                            .w_full()
                            .h(px(32.))
                            .flex()
                            .items_center()
                            .text_sm()
                            .pl(px(4. + item.depth.min(6) as f32 * 12.))
                            .pr_2()
                            .gap_1()
                            .when(o.current == Some(i), |d| d.bg(selected))
                            .hover(move |d| d.bg(hover))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                            });
                        let mut arrow = div().id(("fold-section", i)).w(px(18.)).flex_none();
                        if o.branch(i) {
                            arrow = arrow
                                .cursor_pointer()
                                .child(s.glyph(
                                    if o.collapsed.contains(&i) {
                                        Icon::ChevronRight
                                    } else {
                                        Icon::ChevronDown
                                    },
                                    14.,
                                ))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    cx.stop_propagation();
                                    if s.pdf.sidebar_epoch != epoch {
                                        return;
                                    }
                                    if let Some(o) =
                                        s.pdf.sidebar.as_mut().and_then(|b| b.outline.as_mut())
                                    {
                                        o.fold(Some(i), !o.collapsed.contains(&i));
                                        cx.notify()
                                    }
                                }));
                        }
                        line = line.child(arrow).child(
                            div()
                                .truncate()
                                .min_w_0()
                                .flex_1()
                                .child(item.title.clone()),
                        );
                        #[cfg(all(test, windows))]
                        if i == 1 {
                            line = line.child(
                                canvas(
                                    |b, _, _| {
                                        crate::smoke::PDF_SECTION.with(|p| p.set(Some(b.center())))
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                        }
                        if let Some(page) = item.page {
                            let view = item.view;
                            let stamp = o.stamp;
                            let path = t.path.clone();
                            let owner = cx.weak_entity();
                            return Some(
                                line.cursor_pointer()
                                    .child(div().text_xs().child(page.to_string()))
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        if s.pdf.sidebar_epoch == epoch {
                                            s.goto_pdf_destination(page, view, stamp, w, cx)
                                        }
                                    }))
                                    .context_menu(move |menu, _, _| {
                                        menu.item(Self::pdf_link_item(
                                            owner.clone(),
                                            path.clone(),
                                            page,
                                        ))
                                    })
                                    .into_any_element(),
                            );
                        }
                        Some(line.text_color(s.muted_text()).into_any_element())
                    })
                    .collect()
            }),
        )
        .with_decoration(Viewport(o.viewport.clone()))
        .track_scroll(&o.scroll)
        .size_full()
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Outline, PdfSection};
    #[test]
    fn expand_only_ancestors_of_current_section() {
        let mut outline = Outline {
            entries: [(0, 1), (1, 3), (2, 5), (0, 7), (1, 8)]
                .into_iter()
                .map(|(depth, page)| PdfSection {
                    depth,
                    page: Some(page),
                    view: None,
                    title: page.to_string(),
                })
                .collect(),
            collapsed: [0, 1, 3].into_iter().collect(),
            ..Default::default()
        };
        outline.rebuild();
        assert_eq!(outline.visible, [0, 3]);
        outline.follow(6);
        assert_eq!(outline.visible, [0, 1, 2, 3]);
        assert_eq!(outline.current, Some(2));
        outline.follow(8);
        assert_eq!(outline.visible, [0, 1, 2, 3, 4]);
        assert_eq!(outline.current, Some(4))
    }
}
