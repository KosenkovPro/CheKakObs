use super::*;

const SIZE: usize = 32;

#[derive(Default)]
pub(crate) struct Pages {
    pub(super) index: usize,
    pub(super) start: u32,
    pub(super) truncated: bool,
    visible: Vec<usize>,
}

impl Pages {
    pub(super) fn base(count: usize, truncated: bool) -> Self {
        Self {
            visible: (0..count).collect(),
            truncated,
            ..Default::default()
        }
    }

    pub(super) fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.visible
            .iter()
            .skip(self.index * SIZE)
            .take(SIZE)
            .copied()
    }

    pub(super) fn new(lines: &[vault::ReadingLine], start: u32, truncated: bool) -> Self {
        let mut pages = Self {
            start,
            truncated,
            ..Default::default()
        };
        pages.refresh(lines);
        pages
    }

    pub(super) fn refresh(&mut self, lines: &[vault::ReadingLine]) {
        self.visible = visible_lines(lines).map(|(i, _)| i).collect();
        self.index = self.index.min(self.count() - 1);
    }

    pub(super) fn count(&self) -> usize {
        self.visible.len().div_ceil(SIZE).max(1)
    }

    pub(super) fn is_first(&self, index: usize) -> bool {
        self.visible.get(self.index * SIZE) == Some(&index)
    }
}

impl Content {
    pub(crate) fn page_lines(&self) -> impl Iterator<Item = (usize, &vault::ReadingLine)> {
        self.pages
            .indices()
            .filter_map(|i| self.lines.get(i).map(|line| (i, line)))
    }
}

impl Desk {
    pub(super) fn set_preview_page(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
            || !self.workspace.page_preview
            || !self.hover.as_ref().is_some_and(|h| h.valid(self, cx))
        {
            return Err("Preview unavailable");
        }
        let h = self.hover.as_mut().ok_or("Preview closed")?;
        let data = h
            .result
            .as_mut()
            .and_then(|r| r.as_mut().ok())
            .filter(|data| {
                data.picture.is_none() && data.media.is_none() && index < data.pages.count()
            })
            .ok_or("Unknown preview page")?;
        if let Some(base) = &data.base
            && self.v.base_changed(&data.path, &base.revision)
        {
            return Err("Base changed. Reopen preview");
        }
        data.pages.index = index;
        h.serial = next_serial();
        h.generation = Arc::new(());
        h.scroll = ScrollHandle::new();
        self.load_preview_covers(cx);
        cx.notify();
        Ok(())
    }
}

impl card::Navigation {
    pub(super) fn pages(&self, data: &Content, lang: vault::UiLanguage) -> Option<AnyElement> {
        let pages = &data.pages;
        let count = pages.count();
        if count == 1 && !pages.truncated {
            return None;
        }
        let mut bar = div()
            .id("preview-pages")
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .text_sm()
            .mb_1()
            .overflow_x_scroll();
        if count > 1 {
            for (prev, label, title) in [
                (true, "‹", lang.text("Предыдущая страница", "Previous page")),
                (false, "›", lang.text("Следующая страница", "Next page")),
            ] {
                if !prev {
                    bar = bar.child(div().whitespace_nowrap().child(format!(
                        "{} / {}",
                        pages.index + 1,
                        count
                    )));
                }
                let index = if prev {
                    (pages.index + count - 1) % count
                } else {
                    (pages.index + 1) % count
                };
                let nav = self.clone();
                bar = bar.child(
                    div()
                        .id(("preview-turn", usize::from(prev)))
                        .role(Role::Button)
                        .aria_label(title)
                        .cursor_pointer()
                        .rounded_sm()
                        .px_2()
                        .hover(|d| d.bg(rgba(0x88888848)))
                        .child(label)
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = nav.desk.update(cx, |desk, cx| {
                                if desk.hover.as_ref().is_some_and(|h| {
                                    nav.generation.ptr_eq(&Arc::downgrade(&h.generation))
                                }) {
                                    let _ = desk.set_preview_page(index, cx);
                                }
                            });
                        }),
                );
            }
        }
        if pages.truncated {
            bar = bar.child(
                div()
                    .text_xs()
                    .whitespace_nowrap()
                    .child(if data.base.is_some() {
                        lang.text("Продолжение в базе", "More in base")
                    } else {
                        lang.text("Продолжение в заметке", "More in note")
                    }),
            );
        }
        Some(bar.into_any_element())
    }
}
