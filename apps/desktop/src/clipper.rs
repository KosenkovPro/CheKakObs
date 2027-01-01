use super::*;
use vault::web::{Clip, ClipDraft};
mod mcp;

const CHUNK: usize = 16_384;
const CHOICES_PER_PAGE: usize = 24;

fn clip_chunk(text: &str, index: usize) -> &str {
    let start = text.floor_char_boundary(index * CHUNK);
    let end = text.floor_char_boundary(((index + 1) * CHUNK).min(text.len()));
    &text[start..end]
}

pub(super) struct Panel {
    source_window: Option<AnyWindowHandle>,
    reader_variant: Option<(Clip, usize)>,
    clip: Clip,
    site: String,
    rule_status: String,
    title: Entity<InputState>,
    folder: Entity<InputState>,
    draft: Option<ClipDraft>,
    review_id: u64,
    source_digest: String,
    draft_digest: String,
    template: Option<String>,
    choices: Option<(Vec<String>, usize)>,
    error: String,
    page: usize,
}
impl Panel {
    fn switch_reader_format(&mut self) -> bool {
        if self.draft.is_some() || self.choices.is_some() {
            return false;
        }
        let Some((variant, _)) = &mut self.reader_variant else {
            return false;
        };
        std::mem::swap(&mut self.clip, variant);
        self.source_digest = crate::mcp_session::digest_hex(self.clip.preview());
        self.review_id = self.review_id.wrapping_add(1);
        self.page = 0;
        self.error.clear();
        true
    }

    fn visible_page(&self) -> (usize, usize) {
        if let Some((items, start)) = &self.choices {
            return (
                start / CHOICES_PER_PAGE,
                items.len().div_ceil(CHOICES_PER_PAGE).max(1),
            );
        }
        let text = self
            .draft
            .as_ref()
            .map_or_else(|| self.clip.preview(), ClipDraft::markdown);
        let pages = text.len().div_ceil(CHUNK).max(1);
        (self.page.min(pages - 1), pages)
    }

    fn show_page(&mut self, page: usize) -> bool {
        if page >= self.visible_page().1 {
            return false;
        }
        if let Some((_, start)) = &mut self.choices {
            *start = page * CHOICES_PER_PAGE;
        } else {
            self.page = page;
        }
        true
    }
}

impl Desk {
    pub(super) fn import_clip(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&Cmd::ImportClip) || self.clip.is_some() {
            return;
        }
        let result = live_table::clipboard(cx)
            .and_then(|item| item.text())
            .ok_or_else(|| "В буфере обмена нет текста".to_owned())
            .and_then(|s| Clip::decode(&s));
        let clip = match result {
            Ok(c) => c,
            Err(e) => {
                self.status = crate::web::messages::display(&e, self.appearance.language);
                cx.notify();
                return;
            }
        };
        self.show_clip(clip, None, None, w, cx);
    }
    pub(super) fn show_clip(
        &mut self,
        clip: Clip,
        source_window: Option<AnyWindowHandle>,
        reader_variant: Option<(Clip, usize)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.clip.is_some() {
            return;
        }
        let lang = self.appearance.language;
        let site = match clip.origin() {
            Ok(site) => site,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        let mut rule_status = String::new();
        let mut initial_folder = self.workspace.web_folder.clone();
        let mut template = None;
        if let Some(rule) = self.workspace.clip_rules.get(&site) {
            match self.v.check_clip_rule(&self.workspace.journal, rule) {
                Ok(()) => {
                    initial_folder = rule.folder.clone();
                    template = rule.template.clone();
                    rule_status = "Папка и шаблон выбраны по правилу сайта".into();
                }
                Err(error) => rule_status = format!("Правило пропущено · {error}"),
            }
        }
        let title = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(lang.text("Название заметки", "Note title"))
                .default_value(clip.title.clone())
        });
        let folder = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(lang.text(
                    "Оставьте пустым для корня хранилища",
                    "Leave blank for the vault root",
                ))
                .default_value(initial_folder)
        });
        title.update(cx, |v, cx| v.focus(w, cx));
        self.clip = Some(Panel {
            source_window,
            reader_variant,
            source_digest: crate::mcp_session::digest_hex(clip.preview()),
            draft_digest: String::new(),
            clip,
            site,
            rule_status,
            title,
            folder,
            draft: None,
            review_id: 0,
            template,
            choices: None,
            error: String::new(),
            page: 0,
        });
        cx.notify();
    }
    pub(super) fn close_clip(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let source = self.clip.take().and_then(|panel| panel.source_window);
        self.focus_document(w, cx);
        if let Some(host) = source
            && self.web.items.iter().any(|page| page.host == Some(host))
        {
            cx.defer(move |cx| {
                let _ = host.update(cx, |_, window, _| window.activate_window());
            });
        }
        cx.notify();
    }
    fn set_clip_rule(&mut self, remember: bool, cx: &mut Context<Self>) {
        let Some(p) = &mut self.clip else { return };
        let mut next = self.workspace.clone();
        if remember {
            let Some(draft) = &p.draft else { return };
            next.clip_rules.insert(p.site.clone(), draft.rule());
        } else {
            next.clip_rules.remove(&p.site);
        }
        match self.v.save_workspace(&self.workspace, &next) {
            Err(e) => p.error = e,
            Ok(()) => {
                self.workspace = next;
                p.error.clear();
                p.rule_status = if remember {
                    "Правило сохранено для следующих вырезок".into()
                } else {
                    "Правило удалено. Текущая вырезка не изменена".into()
                };
            }
        }
        cx.notify();
    }
    fn review_clip(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.clip else { return };
        let checked = p
            .draft
            .as_ref()
            .and_then(|draft| draft.template_source())
            .map(|(path, revision)| self.check_template_editor(path, revision, cx))
            .transpose();
        let Some(p) = &mut self.clip else { return };
        p.error.clear();
        p.page = 0;
        if let Err(message) = checked {
            p.draft = None;
            p.error = message;
        } else if let Some(draft) = p.draft.take() {
            match Arc::make_mut(&mut self.v).save_clip(draft) {
                Err(e) => p.error = e,
                Ok(path) => {
                    self.clip = None;
                    self.after_notes_changed([path.clone()].into(), cx);
                    self.status = format!(
                        "{} · {path}",
                        self.appearance
                            .language
                            .text("Вырезка сохранена", "Clip saved")
                    );
                    self.open(path, w, cx);
                }
            }
        } else {
            match self.v.prepare_clip_localized(
                &p.folder.read(cx).value(),
                &p.title.read(cx).value(),
                &p.clip,
                p.template
                    .as_deref()
                    .map(|path| (&self.workspace.journal, path)),
                self.appearance.language,
            ) {
                Ok(draft) => {
                    let checked = draft
                        .template_source()
                        .map(|(path, revision)| self.check_template_editor(path, revision, cx))
                        .transpose();
                    let Some(p) = &mut self.clip else { return };
                    if let Err(message) = checked {
                        p.error = message;
                        cx.notify();
                        return;
                    }
                    p.review_id += 1;
                    p.draft_digest = crate::mcp_session::digest_hex(draft.markdown());
                    p.draft = Some(draft);
                }
                Err(e) => p.error = e,
            }
        }
        cx.notify();
    }
    pub(super) fn clip_view(&self, p: &Panel, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_md()
                .bg(self.selected())
                .cursor_pointer()
                .hover(|b| b.bg(self.accent()))
                .child(label)
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .rounded_lg()
            .shadow_lg()
            .bg(self.panel())
            .w_full()
            .h_full()
            .max_w(px(760.))
            .max_h(px(780.))
            .child(div().text_xl().child(if p.clip.is_structured() {
                lang.text("Веб-вырезка · Markdown", "Web clip · Markdown")
            } else {
                lang.text("Веб-вырезка", "Web clip")
            }))
            .child(
                div()
                    .text_sm()
                    .child(format!(
                        "{} · {}",
                        lang.text("Источник", "Source"),
                        p.clip.url
                    ))
                    .max_h(px(78.))
                    .id("clip-url")
                    .overflow_y_scroll(),
            );
        if let Some((_, count)) = &p.reader_variant
            && p.draft.is_none()
            && p.choices.is_none()
        {
            let label = if p.clip.is_structured() {
                lang.text("Обычный текст", "Plain text")
            } else {
                lang.text("Markdown со ссылками", "Markdown with links")
            };
            panel = panel.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .child(format!(
                        "{} · {count}",
                        lang.text("Доступно ссылок", "Available links")
                    ))
                    .child(
                        button("clip-format", label).on_click(cx.listener(|s, _, _, cx| {
                            if s.clip.as_mut().is_some_and(Panel::switch_reader_format) {
                                cx.notify();
                            }
                        })),
                    ),
            );
        }
        let (done, total) = p.clip.task_counts();
        if total > 0 {
            let label = self
                .appearance
                .language
                .text("Выполнено задач", "Tasks completed");
            panel = panel.child(div().text_sm().child(format!("{label} · {done} / {total}")));
        }
        let saved = self.workspace.clip_rules.get(&p.site);
        if p.choices.is_none()
            && (saved.is_some() || p.draft.is_some() || !p.rule_status.is_empty())
        {
            let mut row = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .text_sm()
                .child(format!(
                    "{} · {}",
                    lang.text("Правило", "Site rule"),
                    p.site
                ));
            if let Some(draft) = &p.draft
                && saved != Some(&draft.rule())
            {
                row = row.child(
                    button(
                        "clip-remember",
                        if saved.is_some() {
                            lang.text("Обновить папку и шаблон", "Update folder and template")
                        } else {
                            lang.text("Запомнить папку и шаблон", "Remember folder and template")
                        },
                    )
                    .on_click(cx.listener(|s, _, _, cx| s.set_clip_rule(true, cx))),
                );
            }
            if saved.is_some() {
                row = row.child(
                    button("clip-forget", lang.text("Забыть сайт", "Forget site"))
                        .on_click(cx.listener(|s, _, _, cx| s.set_clip_rule(false, cx))),
                );
            }
            panel = panel.child(row);
            if !p.rule_status.is_empty() {
                panel = panel.child(
                    div()
                        .text_sm()
                        .child(crate::web::messages::display(&p.rule_status, lang)),
                );
            }
        }
        let mut footer = div().flex().items_center().flex_wrap().gap_2();
        if let Some((items, start)) = &p.choices {
            panel = panel.child(lang.text("Выберите шаблон","Choose a template")).child(div().text_sm().child(lang.text("Для размещения вырезки и ссылки добавьте {{content}} и {{source}} отдельными абзацами. По умолчанию они появятся в конце заметки.","Place {{content}} and {{source}} in separate paragraphs to position the clip and source link. By default, both appear at the end of the note.")));
            let mut list = div()
                .id(("clip-templates", *start))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll();
            for (i, path) in items.iter().enumerate().skip(*start).take(CHOICES_PER_PAGE) {
                let value = path.clone();
                list = list.child(
                    div()
                        .id(("clip-template", i))
                        .p_2()
                        .rounded_md()
                        .cursor_pointer()
                        .when(p.template.as_ref() == Some(path), |d| d.bg(self.selected()))
                        .hover(|d| d.bg(self.selected()))
                        .child(path.clone())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = &mut s.clip {
                                p.template = Some(value.clone());
                                p.choices = None;
                                p.page = 0;
                                cx.notify();
                            }
                        })),
                );
            }
            panel = panel.child(list);
            footer = footer
                .child(
                    button("clip-return", lang.text("Назад", "Back")).on_click(cx.listener(
                        |s, _, _, cx| {
                            if let Some(p) = &mut s.clip {
                                p.choices = None;
                                cx.notify();
                            }
                        },
                    )),
                )
                .child(
                    button("clip-none", lang.text("Без шаблона", "No template")).on_click(
                        cx.listener(|s, _, _, cx| {
                            if let Some(p) = &mut s.clip {
                                p.template = None;
                                p.choices = None;
                                cx.notify();
                            }
                        }),
                    ),
                );
            let (page, pages) = p.visible_page();
            if pages > 1 {
                for (id, label, next) in [
                    ("clip-up", "‹", page.saturating_sub(1)),
                    ("clip-down", "›", page + 1),
                ] {
                    if next != page && next < pages {
                        footer = footer.child(button(id, label).on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(p) = &mut s.clip {
                                    p.show_page(next);
                                    cx.notify();
                                }
                            },
                        )));
                    }
                }
                footer = footer.child(format!("{} / {pages}", page + 1));
            }
        } else {
            if p.clip.csv_count() > 0 {
                panel = panel.child(format!(
                    "{} · {}",
                    lang.text("Таблиц CSV рядом с заметкой", "CSV tables beside the note"),
                    p.clip.csv_count()
                ));
            }
            if p.clip.image_count() > 0 {
                panel = panel.child(format!(
                    "{} · {}",
                    lang.text(
                        "Новых изображений рядом с заметкой",
                        "New images beside the note"
                    ),
                    p.clip.image_count()
                ));
            }
            if p.clip.pdf_pages() > 0 {
                panel = panel.child(format!(
                    "PDF · {} {} · {}",
                    lang.text("страниц", "pages"),
                    p.clip.pdf_pages(),
                    lang.text("белый фон", "white background")
                ));
                if let Some(path) = p.draft.as_ref().and_then(|draft| draft.pdf_path()) {
                    panel = panel.child(div().text_sm().child(path.to_owned()));
                }
            }
            let text = if let Some(d) = &p.draft {
                panel = panel
                    .child(format!(
                        "{} · {}",
                        lang.text("Новая заметка", "New note"),
                        d.path()
                    ))
                    .child(
                        div().text_sm().child(format!(
                            "{} · {}",
                            lang.text("Шаблон", "Template"),
                            p.template
                                .as_deref()
                                .unwrap_or(lang.text("Стандартная вырезка", "Default clip"))
                        )),
                    );
                footer = footer.child(button("clip-edit", lang.text("Назад", "Back")).on_click(
                    cx.listener(|s, _, w, cx| {
                        if let Some(p) = &mut s.clip {
                            p.draft = None;
                            p.page = 0;
                            p.title.update(cx, |v, cx| v.focus(w, cx));
                            cx.notify()
                        }
                    }),
                ));
                d.markdown()
            } else {
                panel = panel
                    .child(lang.text("Название", "Title"))
                    .child(Input::new(&p.title))
                    .child(lang.text("Папка в хранилище", "Vault folder"))
                    .child(Input::new(&p.folder));
                if p.template.is_some() {
                    footer = footer.child(
                        button("clip-reset", lang.text("Без шаблона", "No template")).on_click(
                            cx.listener(|s, _, _, cx| {
                                if let Some(p) = &mut s.clip {
                                    p.template = None;
                                    p.error.clear();
                                    cx.notify();
                                }
                            }),
                        ),
                    );
                }
                if self.workspace.journal.templates {
                    panel = panel.child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                button("clip-layout", lang.text("Шаблон…", "Template…"))
                                    .flex_none()
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(p) = &mut s.clip {
                                            p.error.clear();
                                            match s.v.templates(&s.workspace.journal) {
                                                Ok(items) => p.choices = Some((items, 0)),
                                                Err(e) => p.error = e,
                                            }
                                            cx.notify();
                                        }
                                    })),
                            )
                            .child(div().truncate().child(p.template.clone().unwrap_or_else(
                                || lang.text("Стандартная вырезка", "Default clip").into(),
                            ))),
                    );
                }
                p.clip.preview()
            };
            let (i, pages) = p.visible_page();
            let chunk = clip_chunk(text, i);
            panel = panel.child(
                div()
                    .id(("clip-body", i * 2 + usize::from(p.draft.is_some())))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .child(chunk.to_owned()),
            );
            if pages > 1 {
                footer = footer
                    .child(
                        button("clip-prev", "‹").on_click(cx.listener(|s, _, _, cx| {
                            if let Some(p) = &mut s.clip {
                                p.show_page(p.page.saturating_sub(1));
                                cx.notify()
                            }
                        })),
                    )
                    .child(format!("{} / {pages}", i + 1))
                    .child(
                        button("clip-next", "›").on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = &mut s.clip {
                                p.show_page(p.page + 1);
                                cx.notify()
                            }
                        })),
                    );
            }
            footer = footer
                .child(
                    button("clip-close", lang.text("Отмена", "Cancel"))
                        .on_click(cx.listener(|s, _, w, cx| s.close_clip(w, cx))),
                )
                .child(
                    button(
                        "clip-accept",
                        if p.draft.is_some() && (p.clip.pdf_pages() > 0 || p.clip.csv_count() > 0) {
                            lang.text("Создать заметку и вложения", "Create note and attachments")
                        } else if p.draft.is_some() && p.clip.image_count() > 0 {
                            lang.text("Создать заметку и картинки", "Create note and images")
                        } else if p.draft.is_some() {
                            lang.text("Создать заметку", "Create note")
                        } else {
                            lang.text("Проверить Markdown", "Review Markdown")
                        },
                    )
                    .bg(self.accent())
                    .on_click(cx.listener(|s, _, w, cx| s.review_clip(w, cx))),
                );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(
                panel
                    .when(!p.error.is_empty(), |d| {
                        d.child(crate::web::messages::display(&p.error, lang))
                    })
                    .child(footer),
            )
    }
}
