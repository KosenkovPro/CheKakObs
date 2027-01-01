use super::*;
use serde_json::{Value, json};

#[derive(Clone)]
pub(super) struct Plan {
    session: Arc<()>,
    preview: vault::BookmarkImport,
    pub(super) offset: usize,
}
impl Plan {
    pub(super) fn build(d: &Desk, source: &str) -> Result<Self, &'static str> {
        if d.v.name().is_none() || !d.workspace.bookmarks_enabled {
            return Err("Open vault with bookmarks required");
        }
        Ok(Self {
            session: d.vault_session.clone(),
            preview: vault::BookmarkImport::parse(&d.v, &d.workspace, source)?,
            offset: 0,
        })
    }
    pub(super) fn token(&self) -> String {
        crate::mcp_session::digest_hex(&format!(
            "bookmarks/{:p}/{}/{:?}",
            Arc::as_ptr(&self.session),
            self.offset,
            self.preview.rows()
        ))
    }
    pub(super) fn count(&self) -> usize {
        self.preview.count()
    }
    pub(super) fn rows(&self) -> Vec<Value> {
        self.preview
            .rows()
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let mut row = json!(r);
                row["partial"] = json!(self.preview.partial(i));
                row["selectable"] = json!(r.item.is_some());
                row
            })
            .collect()
    }
    pub(super) fn select_all(&mut self, selected: bool) {
        self.preview.select_all(selected)
    }
    pub(super) fn set_row(&mut self, i: usize, selected: bool) -> Result<(), &'static str> {
        self.preview.set_row(i, selected)
    }
    pub(super) fn commit(
        &self,
        d: &mut Desk,
        cx: &mut Context<Desk>,
    ) -> Result<usize, &'static str> {
        if !Arc::ptr_eq(&self.session, &d.vault_session)
            || d.v.name().is_none()
            || d.mark_edit.is_some()
            || d.mark_transfer.is_some()
            || d.move_progress.is_some()
            || d.rename.is_some()
            || d.deleting.is_some()
            || d.picker.is_some()
            || d.review.is_some()
            || d.recovery_in_progress()
            || cx.has_active_drag()
        {
            return Err("Bookmarks unavailable. Review again");
        }
        for row in self.preview.rows().iter().filter(|r| r.selected) {
            if let Some(vault::MarkItem::Target(
                vault::Bookmark::Heading { path, .. } | vault::Bookmark::Block { path, .. },
            )) = &row.item
                && d.tabs
                    .iter()
                    .any(|t| &t.n.path == path && d.buffer_dirty(t, cx))
            {
                return Err("Save the note first");
            }
        }
        let next = self.preview.apply(&d.v, &d.workspace)?;
        d.v.save_workspace(&d.workspace, &next)
            .map_err(|_| "Could not save bookmarks")?;
        d.workspace = next;
        cx.notify();
        Ok(self.count())
    }
}
impl Preferences {
    pub(super) fn bookmark_import_panel(&self, bg: Rgba, muted: Rgba, cx: &Context<Self>) -> Div {
        let l = self.language;
        let button = |i: usize, title: String| {
            div()
                .id(("bookmark-import", i))
                .role(Role::Button)
                .aria_label(title.clone())
                .tab_index(0)
                .focus_visible(|b| b.underline())
                .cursor_pointer()
                .rounded_md()
                .bg(bg)
                .px_2()
                .py_1()
                .child(title)
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .py_2()
            .border_b_1()
            .border_color(bg);
        let Some(plan) = &self.bookmark_import else {
            return panel.child(button(0, l.text("Импортировать закладки из буфера обмена…",
                "Import bookmarks from clipboard…").into()).on_click(cx.listener(|s,_,_,cx| {
                let plan = cx.read_from_clipboard().and_then(|item| item.text()).and_then(|text| {
                    let owner = s.desk.upgrade()?;
                    Plan::build(owner.read(cx), &text).ok()
                });
                s.error = if plan.is_none() {
                    s.language.text("Откройте хранилище, включите закладки и скопируйте JSON с непустым массивом items до 64 КиБ.",
                        "Open a vault, enable bookmarks and copy JSON up to 64 KiB with a nonempty items array.").into()
                } else { String::new() };
                s.bookmark_import = plan;
                cx.notify();
            }))).child(div().text_xs().text_color(muted).child(l.text(
                "Скопируйте текст из копии bookmarks.json. Новые записи добавятся в конец списка.",
                "Copy text from a copy of bookmarks.json. New entries are appended.")));
        };

        const PAGE: usize = 8;
        let stamp = plan.token();
        let rows = plan.preview.rows();
        let skipped = rows.iter().filter(|r| r.issue.is_some()).count();
        let start = plan.offset;
        let stop = (start + PAGE).min(rows.len());
        panel = panel.child(format!(
            "{} {} · {} {} · {}–{} / {}",
            l.text("Добавить", "Add"),
            plan.count(),
            l.text("Пропущено", "Skipped"),
            skipped,
            start + 1,
            stop,
            rows.len()
        ));
        for (i, row) in rows.iter().enumerate().take(stop).skip(start) {
            let reason = match row.issue {
                Some("empty") => l.text("Нет доступных закладок", "No available bookmarks"),
                Some("limit") => l.text("Превышен лимит", "Limit exceeded"),
                Some("duplicate") => l.text("Повтор", "Duplicate"),
                Some("invalid") => l.text("Некорректная запись", "Invalid entry"),
                Some("missing") => l.text("Нет в хранилище", "Missing"),
                Some("graph") => l.text(
                    "Не удалось перенести настройки графа",
                    "Cannot import graph settings",
                ),
                Some("fragment") => l.text("Фрагмент не определён", "Unresolved fragment"),
                Some(_) => l.text("Тип не поддерживается", "Unsupported type"),
                None => match &row.item {
                    Some(vault::MarkItem::Target(vault::Bookmark::Graph(_))) => {
                        l.text("Глобальный граф", "Global graph")
                    }
                    Some(vault::MarkItem::Group(_)) if row.empty_group => {
                        l.text("Пустая группа", "Empty group")
                    }
                    Some(vault::MarkItem::Group(_)) => l.text("Группа", "Group"),
                    Some(vault::MarkItem::Target(vault::Bookmark::Search {
                        case_sensitive: true,
                        ..
                    })) => l.text("Поиск с учётом регистра", "Case-sensitive search"),
                    Some(vault::MarkItem::Target(vault::Bookmark::Search { .. })) => {
                        l.text("Поиск", "Search")
                    }
                    _ => "",
                },
            };
            let dest = if row.item.as_ref().is_some_and(vault::MarkItem::group) {
                ""
            } else {
                row.destination.as_str()
            };
            let graph_summary = match &row.item {
                Some(vault::MarkItem::Target(vault::Bookmark::Graph(graph))) => {
                    let state = graph.state();
                    let mut summary = format!(
                        "{} · {}% · {} {}",
                        l.text("Масштаб", "Zoom"),
                        (state.zoom * 100.).round() as u32,
                        l.text("Цветовых групп", "Color groups"),
                        state.groups.len()
                    );
                    if let Some(ignored) = row.ignored_graph_fields.filter(|n| *n > 0) {
                        summary.push_str(&format!(
                            " · {} {ignored}",
                            l.text("Пропущено полей", "Ignored fields")
                        ));
                    }
                    summary
                }
                _ => String::new(),
            };
            let text = [reason, row.title.as_str(), dest, graph_summary.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let line = div().pl(px(row.depth as f32 * 9.)).text_sm();
            panel = if row.item.is_none() {
                panel.child(line.text_color(muted).child(text))
            } else {
                let guard = stamp.clone();
                let partial = plan.preview.partial(i);
                let selected = partial || !row.selected;
                panel.child(
                    line.child(
                        button(
                            i + 100,
                            format!(
                                "{} {}",
                                if partial {
                                    "◩"
                                } else if row.selected {
                                    "☑"
                                } else {
                                    "☐"
                                },
                                text
                            ),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) =
                                s.bookmark_import.as_mut().filter(|p| p.token() == guard)
                            {
                                let _ = p.set_row(i, selected);
                                cx.notify();
                            }
                        })),
                    ),
                )
            };
        }
        let mut actions = div().flex().flex_wrap().gap_2();
        for (id, label, to, enabled) in [
            (1, "‹", start.saturating_sub(PAGE), start > 0),
            (2, "›", stop, stop < rows.len()),
        ] {
            if enabled {
                let guard = stamp.clone();
                actions = actions.child(button(id, label.into()).on_click(cx.listener(
                    move |s, _, _, cx| {
                        if let Some(p) = s.bookmark_import.as_mut().filter(|p| p.token() == guard) {
                            p.offset = to;
                            cx.notify();
                        }
                    },
                )));
            }
        }
        for (id, label, value) in [
            (3, l.text("Выбрать всё", "Select all"), true),
            (4, l.text("Снять выбор", "Clear selection"), false),
        ] {
            let guard = stamp.clone();
            actions = actions.child(button(id, label.into()).on_click(cx.listener(
                move |s, _, _, cx| {
                    if let Some(p) = s.bookmark_import.as_mut().filter(|p| p.token() == guard) {
                        p.select_all(value);
                        cx.notify();
                    }
                },
            )));
        }
        if plan.count() > 0 {
            actions = actions.child(button(52, l.text("Применить", "Apply").into()).on_click(
                cx.listener(move |s, _, _, cx| {
                    let Some(plan) = s.bookmark_import.as_ref().filter(|p| p.token() == stamp)
                    else {
                        return;
                    };
                    let Some(owner) = s.desk.upgrade() else {
                        return;
                    };
                    if owner.update(cx, |d, cx| plan.commit(d, cx)).is_ok() {
                        s.bookmark_import = None;
                        s.error.clear();
                    } else {
                        s.error = s
                            .language
                            .text(
                                "Не удалось применить закладки. Повторите просмотр.",
                                "Could not apply bookmarks. Review again.",
                            )
                            .into();
                    }
                    cx.notify();
                }),
            ));
        }
        panel.child(
            actions.child(
                button(53, l.text("Отмена", "Cancel").into()).on_click(cx.listener(
                    |s, _, _, cx| {
                        s.bookmark_import = None;
                        s.error.clear();
                        cx.notify();
                    },
                )),
            ),
        )
    }
}
