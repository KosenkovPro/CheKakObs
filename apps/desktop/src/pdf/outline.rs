use super::*;
use std::collections::BTreeSet;
use vault::PdfSection;

#[derive(Default)]
pub(super) struct Outline {
    request: Arc<()>,
    stamp: Stamp,
    entries: Vec<PdfSection>,
    visible: Vec<usize>,
    collapsed: BTreeSet<usize>,
    current: Option<usize>,
    message: String,
    scroll: UniformListScrollHandle,
}
impl Outline {
    pub(super) fn stale(&self, stamp: Stamp) -> bool {
        self.stamp.is_some() && self.stamp != stamp
    }
    fn branch(&self, i: usize) -> bool {
        self.entries
            .get(i + 1)
            .is_some_and(|next| next.depth > self.entries[i].depth)
    }
    fn rebuild(&mut self) {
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
    pub(super) fn follow(&mut self, page: u32) {
        let index = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.page.filter(|&p| p <= page).map(|p| (p, i)))
            .max()
            .map(|(_, i)| i);
        if index == self.current {
            return;
        }
        self.current = index;
        if let Some(i) = index {
            if self.visible.binary_search(&i).is_err() {
                let mut depth = self.entries[i].depth;
                for j in (0..i).rev() {
                    if self.entries[j].depth < depth {
                        depth = self.entries[j].depth;
                        self.collapsed.remove(&j);
                        if depth == 0 {
                            break;
                        }
                    }
                }
                self.rebuild()
            }
            if let Ok(row) = self.visible.binary_search(&i) {
                self.scroll.scroll_to_item(row, ScrollStrategy::Nearest)
            }
        }
    }
}
fn load(v: &Vault, path: &str) -> vault::Result<(Vec<PdfSection>, Stamp, u32)> {
    #[cfg(windows)]
    {
        let stamp = v.pdf_stamp(path);
        let (body, count) = isolated(&v.pdf_bytes(path)?, 0, "--pdf-outline-stdio")?;
        if stamp.is_none() || stamp != v.pdf_stamp(path) {
            return Err("Документ изменился".into());
        }
        let entries = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        Ok((entries, stamp, count))
    }
    #[cfg(not(windows))]
    {
        let _ = (v, path);
        Err("Оглавление доступно в Windows".into())
    }
}
impl Desk {
    #[cfg(all(test, windows))]
    pub(crate) fn outline_state(&self) -> Option<(usize, Option<usize>, &str)> {
        let o = self.pdf.sidebar.as_ref()?.outline.as_ref()?;
        Some((o.visible.len(), o.current, &o.message))
    }
    pub(super) fn switch_outline(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(side) = self.pdf.sidebar.as_mut() else {
            return;
        };
        let Some(t) = &self.pdf.active else { return };
        self.view_focus.focus(w, cx);
        cx.notify();
        side.current = 0;
        if side.outline.take().is_some() {
            return;
        }
        let path = t.path.clone();
        let outline = Outline {
            message: "Загрузка…".into(),
            ..Default::default()
        };
        let request = outline.request.clone();
        side.outline = Some(outline);
        let vault = self.v.clone();
        let task = cx
            .background_executor()
            .spawn(async move { load(&vault, &path) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(side) = &mut s.pdf.sidebar else {
                    return;
                };
                let Some(o) = &mut side.outline else { return };
                if !Arc::ptr_eq(&o.request, &request) {
                    return;
                }
                match result {
                    Ok((entries, stamp, count)) if side.count == 0 || side.count == count => {
                        o.stamp = stamp;
                        o.entries = entries;
                        o.rebuild();
                        o.message = if o.entries.is_empty() {
                            "В документе нет оглавления".into()
                        } else {
                            String::new()
                        };
                        if let Some(t) = &s.pdf.active {
                            o.follow(t.page)
                        }
                    }
                    Ok(_) => o.message = "Не совпадает количество страниц".into(),
                    Err(e) => o.message = e,
                }
                cx.notify()
            });
        })
        .detach()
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
                        let &i = o.visible.get(row)?;
                        let item = &o.entries[i];
                        let label = item.title.clone();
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
                            .when(o.current == Some(i), |d| d.bg(rgb(0x51436f)))
                            .hover(|d| d.bg(rgb(0x47424f)))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                            });
                        let mut arrow = div().id(("fold-section", i)).w(px(18.)).flex_none();
                        if o.branch(i) {
                            arrow = arrow
                                .cursor_pointer()
                                .child(if o.collapsed.contains(&i) {
                                    "▸"
                                } else {
                                    "▾"
                                })
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(o) =
                                        s.pdf.sidebar.as_mut().and_then(|b| b.outline.as_mut())
                                    {
                                        if !o.collapsed.remove(&i) {
                                            o.collapsed.insert(i);
                                        }
                                        o.rebuild();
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
                            let path = t.path.clone();
                            let owner = cx.weak_entity();
                            return Some(
                                line.cursor_pointer()
                                    .child(div().text_xs().child(page.to_string()))
                                    .on_click(
                                        cx.listener(move |s, _, w, cx| {
                                            s.goto_pdf_page(page, w, cx)
                                        }),
                                    )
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
                        Some(line.text_color(rgb(0xb0aebb)).into_any_element())
                    })
                    .collect()
            }),
        )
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
