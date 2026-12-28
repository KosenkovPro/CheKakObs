use super::*;

impl Desk {
    pub(super) fn annotation_bar(&self, t: &PdfTarget, cx: &Context<Self>) -> impl IntoElement {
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
            "Загрузка аннотаций…".to_owned()
        } else if page.is_none_or(|p| p.geometry.is_none()) {
            "Аннотации недоступны".to_owned()
        } else if let Some(i) = index {
            format!("Аннотация {} из {} · {}", i + 1, marks.len(), marks[i].id)
        } else if t.annotation().is_some() {
            "Аннотация не найдена на странице".to_owned()
        } else if marks.is_empty() {
            "На странице нет доступных аннотаций".to_owned()
        } else {
            format!("Аннотаций на странице · {}", marks.len())
        };
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_1()
            .text_sm()
            .child(status);
        for (command, label, enabled) in [
            ("previous-mark", "‹", !marks.is_empty()),
            ("next-mark", "›", !marks.is_empty()),
            ("copy-mark", "Копировать ссылку", index.is_some()),
            ("annotations", "Скрыть", true),
        ] {
            let target = t.clone();
            bar = bar.child(
                div()
                    .id(command)
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .child(label)
                    .when(!enabled, |d| d.opacity(0.45))
                    .when(enabled, |d| {
                        d.cursor_pointer()
                            .hover(|d| d.bg(rgb(0x514280)))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.pdf.active.as_ref() == Some(&target)
                                    && s.pdf.browse_annotations
                                {
                                    s.pdf_key(command, w, cx)
                                }
                            }))
                    }),
            );
        }
        bar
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
        let Some(entry) = self.pdf.cache.get(&key(t)) else {
            return;
        };
        let Ok(page) = &entry.result else { return };
        let marks = &page.annotations;
        if marks.is_empty() {
            return;
        }
        if entry.stamp.is_none() || self.v.pdf_stamp(&t.path) != entry.stamp {
            self.pdf.message = "PDF изменился. Обновите страницу".into();
            self.pdf_pages(true, cx);
            return;
        }
        let current = t
            .annotation()
            .and_then(|id| marks.iter().position(|a| a.id == id));
        if command == "copy-mark" {
            let Some(i) = current else { return };
            let mut fragment = format!("#page={}&annotation={}", t.page, marks[i].id);
            if let Some(color) = t.color {
                fragment.push_str(&format!(
                    "&color={},{},{}",
                    color >> 16,
                    (color >> 8) & 255,
                    color & 255
                ));
            }
            let result = self
                .tabs
                .get(self.active)
                .ok_or_else(|| "Откройте заметку".to_string())
                .and_then(|tab| {
                    self.v
                        .new_link(&tab.n.path, &t.path, &fragment, None, self.workspace.links)
                });
            self.pdf.message = match result {
                Ok(link) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(link));
                    "Ссылка скопирована".into()
                }
                Err(e) => e,
            };
        } else {
            let next = if command == "next-mark" {
                current.map_or(0, |i| (i + 1) % marks.len())
            } else {
                (current.unwrap_or(0) + marks.len() - 1) % marks.len()
            };
            let mut target = PdfTarget::new(t.path.clone());
            target.page = t.page;
            target.annotation = Some((t.page, marks[next].id.clone()));
            if let Some(tab) = self.pdf.tabs.iter_mut().find(|tab| tab.path == target.path) {
                tab.link = vault::PdfLink::capture(&target, entry.stamp);
            }
            self.pdf.active = Some(target);
            self.pdf.find = None;
            self.pdf.region = None;
            self.pdf.zoom = 0;
            self.pdf.scroll.set_offset(Default::default());
        }
        self.view_focus.focus(w, cx);
    }
}
