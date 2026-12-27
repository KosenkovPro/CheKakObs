use super::*;
use vault::web::{Clip, ClipDraft};
mod mcp;

pub(super) struct Panel {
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
                self.status = e;
                cx.notify();
                return;
            }
        };
        self.show_clip(clip, w, cx);
    }
    pub(super) fn show_clip(&mut self, clip: Clip, w: &mut Window, cx: &mut Context<Self>) {
        if self.clip.is_some() {
            return;
        }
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
                .placeholder("Название заметки")
                .default_value(clip.title.clone())
        });
        let folder = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Оставьте пустым для корня хранилища")
                .default_value(initial_folder)
        });
        title.update(cx, |v, cx| v.focus(w, cx));
        self.clip = Some(Panel {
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
        self.clip = None;
        self.focus_document(w, cx);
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
        let Some(p) = &mut self.clip else { return };
        p.error.clear();
        p.page = 0;
        if let Some(draft) = p.draft.take() {
            match Arc::make_mut(&mut self.v).save_clip(draft) {
                Err(e) => p.error = e,
                Ok(path) => {
                    self.clip = None;
                    self.after_notes_changed(cx);
                    self.status = format!("Вырезка сохранена · {path}");
                    self.open(path, w, cx);
                }
            }
        } else {
            match self.v.prepare_clip_with_template(
                &p.folder.read(cx).value(),
                &p.title.read(cx).value(),
                &p.clip,
                p.template
                    .as_deref()
                    .map(|path| (&self.workspace.journal, path)),
            ) {
                Ok(draft) => {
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
                "Веб-вырезка · Markdown"
            } else {
                "Веб-вырезка"
            }))
            .child(
                div()
                    .text_sm()
                    .child(format!("Источник · {}", p.clip.url))
                    .max_h(px(78.))
                    .id("clip-url")
                    .overflow_y_scroll(),
            );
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
                .child(format!("Правило · {}", p.site));
            if let Some(draft) = &p.draft {
                if saved != Some(&draft.rule()) {
                    row = row.child(
                        button(
                            "clip-remember",
                            if saved.is_some() {
                                "Обновить папку и шаблон"
                            } else {
                                "Запомнить папку и шаблон"
                            },
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.set_clip_rule(true, cx))),
                    );
                }
            }
            if saved.is_some() {
                row = row.child(
                    button("clip-forget", "Забыть сайт")
                        .on_click(cx.listener(|s, _, _, cx| s.set_clip_rule(false, cx))),
                );
            }
            panel = panel.child(row);
            if !p.rule_status.is_empty() {
                panel = panel.child(div().text_sm().child(p.rule_status.clone()));
            }
        }
        let mut footer = div().flex().items_center().flex_wrap().gap_2();
        if let Some((items, start)) = &p.choices {
            panel = panel.child("Выберите шаблон").child(div().text_sm().child("Для размещения вырезки и ссылки добавьте {{content}} и {{source}} отдельными абзацами. По умолчанию они появятся в конце заметки."));
            let mut list = div()
                .id(("clip-templates", *start))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll();
            for (i, path) in items.iter().enumerate().skip(*start).take(24) {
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
                    button("clip-return", "Назад").on_click(cx.listener(|s, _, _, cx| {
                        if let Some(p) = &mut s.clip {
                            p.choices = None;
                            cx.notify();
                        }
                    })),
                )
                .child(
                    button("clip-none", "Без шаблона").on_click(cx.listener(|s, _, _, cx| {
                        if let Some(p) = &mut s.clip {
                            p.template = None;
                            p.choices = None;
                            cx.notify();
                        }
                    })),
                );
            if items.len() > 24 {
                for (id, label, next) in [
                    ("clip-up", "‹", start.saturating_sub(24)),
                    ("clip-down", "›", start + 24),
                ] {
                    if next != *start && next < items.len() {
                        footer = footer.child(button(id, label).on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some((_, offset)) =
                                    s.clip.as_mut().and_then(|p| p.choices.as_mut())
                                {
                                    *offset = next;
                                    cx.notify();
                                }
                            },
                        )));
                    }
                }
                footer = footer.child(format!("{} / {}", start / 24 + 1, items.len().div_ceil(24)));
            }
        } else {
            let text = if let Some(d) = &p.draft {
                panel = panel.child(format!("Новая заметка · {}", d.path())).child(
                    div().text_sm().child(format!(
                        "Шаблон · {}",
                        p.template.as_deref().unwrap_or("Стандартная вырезка")
                    )),
                );
                footer = footer.child(button("clip-edit", "Назад").on_click(cx.listener(
                    |s, _, w, cx| {
                        if let Some(p) = &mut s.clip {
                            p.draft = None;
                            p.page = 0;
                            p.title.update(cx, |v, cx| v.focus(w, cx));
                            cx.notify()
                        }
                    },
                )));
                d.markdown()
            } else {
                panel = panel
                    .child("Название")
                    .child(Input::new(&p.title))
                    .child("Папка в хранилище")
                    .child(Input::new(&p.folder));
                if p.template.is_some() {
                    footer = footer.child(button("clip-reset", "Без шаблона").on_click(
                        cx.listener(|s, _, _, cx| {
                            if let Some(p) = &mut s.clip {
                                p.template = None;
                                p.error.clear();
                                cx.notify();
                            }
                        }),
                    ));
                }
                if self.workspace.journal.templates {
                    panel = panel.child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(button("clip-layout", "Шаблон…").flex_none().on_click(
                                cx.listener(|s, _, _, cx| {
                                    if let Some(p) = &mut s.clip {
                                        p.error.clear();
                                        match s.v.templates(&s.workspace.journal) {
                                            Ok(items) => p.choices = Some((items, 0)),
                                            Err(e) => p.error = e,
                                        }
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(
                                div().truncate().child(
                                    p.template
                                        .clone()
                                        .unwrap_or_else(|| "Стандартная вырезка".into()),
                                ),
                            ),
                    );
                }
                p.clip.preview()
            };
            const PAGE: usize = 16384;
            let pages = text.len().div_ceil(PAGE).max(1);
            let i = p.page.min(pages - 1);
            let chunk =
                &text[text.floor_char_boundary(i * PAGE)..text.floor_char_boundary((i + 1) * PAGE)];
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
                                p.page = p.page.saturating_sub(1);
                                cx.notify()
                            }
                        })),
                    )
                    .child(format!("{} / {pages}", i + 1))
                    .child(
                        button("clip-next", "›").on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = &mut s.clip {
                                p.page = (p.page + 1).min(pages - 1);
                                cx.notify()
                            }
                        })),
                    );
            }
            footer = footer
                .child(
                    button("clip-close", "Отмена")
                        .on_click(cx.listener(|s, _, w, cx| s.close_clip(w, cx))),
                )
                .child(
                    button(
                        "clip-accept",
                        if p.draft.is_some() {
                            "Создать заметку"
                        } else {
                            "Проверить Markdown"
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
                    .when(!p.error.is_empty(), |d| d.child(p.error.clone()))
                    .child(footer),
            )
    }
}
