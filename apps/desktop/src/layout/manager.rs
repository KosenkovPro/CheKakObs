use super::*;
mod mcp;
mod preview;

pub(crate) struct Manager {
    pub name: Entity<InputState>,
    filter: Entity<InputState>,
    cursor: Option<usize>,
    pub(super) search_focus: bool,
    editing: Option<Edit>,
    message: String,
    expanded: Option<String>,
    list: ScrollHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Rename,
    Copy,
    Replace,
    Delete,
}

struct Edit {
    source: String,
    before: Layout,
    changes: Vec<preview::Change>,
    op: Operation,
    draft: String,
}

impl Operation {
    fn needs_name(self) -> bool {
        matches!(self, Self::Rename | Self::Copy)
    }
    fn label(self) -> &'static str {
        match self {
            Self::Rename => "Переименовать",
            Self::Copy => "Создать копию",
            Self::Replace => "Заменить",
            Self::Delete => "Удалить",
        }
    }
}

fn summary(data: &Layout) -> String {
    let groups = data
        .grid
        .as_ref()
        .map_or(if data.split.is_some() { 2 } else { 1 }, |g| g.order.len());
    let windows = data
        .tabs
        .iter()
        .enumerate()
        .filter(|(_, t)| t.detached)
        .map(|(i, t)| t.window_tab.unwrap_or(i))
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        + data.blank_windows.len()
        + data.file_windows.len()
        + data.media_windows.len()
        + data.graph_windows.len();
    let mut line = format!(
        "Заметок {} · Групп {} · Отдельных окон {windows}",
        data.tabs.len(),
        groups
    );
    if !data.pages.is_empty() {
        line.push_str(&format!(" · Веб и видео {}", data.pages.len()));
    }
    let searches = data.group_reading_searches.len() + data.window_reading_searches.len();
    if searches > 0 {
        line.push_str(&format!(" · Панелей поиска в заметках {searches}"));
    }
    let linked = data.window_mirrors.values().map(|m| m.len()).sum::<usize>()
        + data
            .blank_windows
            .iter()
            .map(|w| w.mirrors.len())
            .sum::<usize>()
        + data.main_mirrors.len()
        + data.secondary_mirrors.len()
        + data.branch_mirrors.values().map(|m| m.len()).sum::<usize>();
    if linked > 0 {
        line.push_str(&format!(" · Связанных видов {linked}"));
    }
    line
}

impl Manager {
    fn query(&self, cx: &App) -> String {
        self.filter.read(cx).value().trim().to_lowercase()
    }
    fn composing(&self, cx: &App) -> bool {
        self.name.read(cx).is_composing() || self.filter.read(cx).is_composing()
    }
    fn reset_filter(&mut self) {
        self.cursor = Some(0);
        self.expanded = None;
        self.list = ScrollHandle::new();
    }
}

impl Desk {
    pub(crate) fn show_manager(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.workspace.workspaces || !self.guard_property_input(cx) || self.manager.is_some() {
            return;
        }
        if self.v.name().is_none() {
            self.status = "Сначала откройте папку".into();
            return;
        }
        let name = cx.new(|cx| InputState::new(w, cx).placeholder("Название раскладки"));
        let filter = cx.new(|cx| {
            InputState::new(w, cx).placeholder(if cfg!(target_os = "macos") {
                "Найти по названию или пути · ⌘F"
            } else {
                "Найти по названию или пути · Ctrl+F"
            })
        });
        cx.subscribe(
            &filter,
            |d, input, ev: &gpui_component::input::InputEvent, cx| {
                if matches!(ev, gpui_component::input::InputEvent::Change)
                    && let Some(m) = &mut d.manager
                    && m.filter == input
                {
                    m.reset_filter();
                    cx.notify();
                }
            },
        )
        .detach();
        self.manager = Some(Manager {
            filter,
            cursor: None,
            name: name.clone(),
            editing: None,
            message: String::new(),
            expanded: None,
            list: ScrollHandle::new(),
            search_focus: self.q.read(cx).focus_handle(cx).is_focused(w),
        });
        name.update(cx, |q, cx| q.focus(w, cx));
        cx.notify();
    }

    fn edit_named(&mut self, source: &str, op: Operation, w: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &mut self.manager else { return };
        if !self.workspace.workspaces || m.editing.is_some() || m.composing(cx) {
            return;
        }
        let Some(before) = self.layouts.named.get(source) else {
            return;
        };
        let draft = m.name.read(cx).value().to_string();
        let before = before.clone();
        let changes = if op == Operation::Replace {
            preview::changes(&before, &self.snapshot(w, cx))
        } else {
            vec![]
        };
        let Some(m) = &mut self.manager else { return };
        m.editing = Some(Edit {
            source: source.into(),
            before,
            changes,
            op,
            draft,
        });
        m.message.clear();
        if op.needs_name() {
            let initial = if op == Operation::Copy {
                self.layouts.copy_name(source)
            } else {
                source.into()
            };
            m.name.update(cx, |q, cx| {
                q.set_value(initial, w, cx);
                q.focus(w, cx);
            });
        }
        cx.notify();
    }

    fn cancel_named(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &mut self.manager else { return };
        if m.composing(cx) {
            return;
        }
        if let Some(edit) = m.editing.take() {
            m.message.clear();
            m.name.update(cx, |q, cx| {
                q.set_value(edit.draft, w, cx);
                q.focus(w, cx);
            });
            cx.notify();
        }
    }

    pub(crate) fn manager_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &mut self.manager else { return };
        if m.composing(cx) {
            return;
        }
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        let finding = m.editing.is_none() && m.filter.read(cx).focus_handle(cx).is_focused(w);
        let focus =
            m.editing.is_none() && key == "f" && (mods.control || mods.platform) && !mods.alt;
        if !focus
            && !matches!(key, "enter" | "escape")
            && !(finding && matches!(key, "up" | "down"))
        {
            return;
        }
        cx.stop_propagation();
        w.prevent_default();
        if e.is_held && !matches!(key, "up" | "down") {
            return;
        }
        if focus {
            m.filter.update(cx, |v, cx| {
                v.focus(w, cx);
                v.select_all(w, cx)
            });
            m.cursor.get_or_insert(0);
        } else if key == "escape" {
            if m.editing.is_some() {
                self.cancel_named(w, cx)
            } else if finding && !m.filter.read(cx).value().is_empty() {
                m.filter
                    .update(cx, |v, cx| v.set_value(String::new(), w, cx));
                m.reset_filter();
            } else {
                self.manage(Cmd::DismissLayouts, w, cx);
            }
        } else if finding {
            let q = m.query(cx);
            let names = self
                .layouts
                .named
                .iter()
                .filter(|(name, data)| preview::matches(name, data, &q))
                .map(|(name, _)| name)
                .collect::<Vec<_>>();
            if names.is_empty() {
                return;
            }
            let last = names.len() - 1;
            let index = m.cursor.unwrap_or(0).min(last);
            if key == "enter" {
                self.manage(Cmd::LoadLayout(names[index].clone()), w, cx);
            } else {
                let next = if key == "up" {
                    index.saturating_sub(1)
                } else {
                    (index + 1).min(last)
                };
                m.cursor = Some(next);
                m.list.scroll_to_item(next);
            }
        } else if m.editing.as_ref().is_none_or(|e| e.op.needs_name()) {
            self.manage(Cmd::SaveLayout, w, cx);
        }
        cx.notify();
    }

    fn prepare_named_layout(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.layout_ready()?;
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.deleting.is_some()
            || self.tabs.iter().any(|t| t.opening)
        {
            return Err("Дождитесь загрузки вкладок и завершите операции с файлами".into());
        }
        if !self.guard_window_fields(cx) || !self.sync(w, cx) {
            return Err("Завершите редактирование и разрешите конфликты сохранения".into());
        }
        self.layout_ready()
    }

    fn save_named(&mut self, w: &mut Window, cx: &mut Context<Self>) -> vault::Result<String> {
        let m = self.manager.as_ref().ok_or("Окно закрыто")?;
        let input = m.name.read(cx).value().to_string();
        let mut next = self.layouts.clone();
        let (key, message) = if let Some(edit) = &m.editing {
            let from = edit.source.as_str();
            if next.named.get(from) != Some(&edit.before) {
                return Err("Раскладка изменилась. Отмените действие и выберите её заново".into());
            }
            match edit.op {
                Operation::Rename | Operation::Copy => {
                    let rename = edit.op == Operation::Rename;
                    let to = next.available_name(&input, rename.then_some(from))?;
                    let data = if rename {
                        if let Some(keys) = next.shortcuts.remove(from) {
                            next.shortcuts.insert(to.clone(), keys);
                        }
                        if let Some(id) = next.command_ids.remove(from) {
                            next.command_ids.insert(to.clone(), id);
                        }
                        next.named.remove(from).unwrap()
                    } else {
                        edit.before.clone()
                    };
                    next.named.insert(to.clone(), data);
                    self.commit_layouts(next)?;
                    return Ok(if rename {
                        format!("Раскладка переименована в «{to}»")
                    } else {
                        format!("Создана копия «{to}»")
                    });
                }
                Operation::Delete => {
                    next.named.remove(from);
                    next.shortcuts.remove(from);
                    let removed = next.command_ids.remove(from);
                    let message = format!("Раскладка «{from}» удалена");
                    self.commit_layouts(next)?;
                    if let Some(id) = removed {
                        let mut p = self.workspace.clone();
                        p.pinned_commands.retain(|other| other != &id);
                        p.recent_commands.retain(|other| other != &id);
                        if p != self.workspace {
                            if self.v.save_workspace(&self.workspace, &p).is_err() {
                                return Ok(format!(
                                    "{message}. Не удалось обновить настройки палитры"
                                ));
                            }
                            self.workspace = p;
                        }
                    }
                    return Ok(message);
                }
                Operation::Replace => (from.to_owned(), format!("Раскладка «{from}» обновлена")),
            }
        } else {
            let key = next.available_name(&input, None)?;
            let message = format!("Раскладка «{key}» сохранена");
            (key, message)
        };
        self.prepare_named_layout(w, cx)?;
        if self.layouts != next {
            return Err("Список раскладок изменился. Повторите действие".into());
        }
        let snapshot = self.snapshot(w, cx);
        if let Some(edit) = self.manager.as_ref().and_then(|m| m.editing.as_ref())
            && edit.op == Operation::Replace
            && edit.changes != preview::changes(&edit.before, &snapshot)
        {
            return Err(
                "Документы или графы изменились. Отмените замену и проверьте раскладку заново".into(),
            );
        }
        next.named.insert(key, snapshot);
        self.commit_layouts(next)?;
        Ok(message)
    }

    pub(crate) fn can_switch_layout(&self, name: &str) -> bool {
        self.workspace.workspaces
            && self.file_host.is_none()
            && self.layouts.named.contains_key(name)
            && self.review.is_none()
            && self.move_progress.is_none()
            && self.deleting.is_none()
            && self.rename.is_none()
            && self.mark_edit.is_none()
            && self.proposal.is_none()
            && self.pairing.is_none()
            && self.publish.is_none()
            && self.clip.is_none()
            && self.slides.is_none()
    }

    fn switch_layout(
        &mut self,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<usize> {
        if !self.can_switch_layout(name) || self.picker.is_some() {
            return Err(
                "Раскладка недоступна. Проверьте список и завершите открытые действия".into(),
            );
        }
        if !self.can_leave_recording(cx) {
            return Err(self.status.clone());
        }
        if self.jump_busy(cx) {
            return Err("Завершите ввод перед сменой раскладки".into());
        }
        let data = self.layouts.named[name].clone();
        self.prepare_named_layout(w, cx)?;
        if self.layouts.named.get(name) != Some(&data) {
            return Err("Раскладка изменилась. Выберите её заново".into());
        }
        self.manager = None;
        let missing = self.restore_layout_windows(data, w, cx);
        if let Ok(id) = self.layout_command_id(name) {
            self.remember_id(&id);
        }
        Ok(missing)
    }

    pub(crate) fn manage(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        if let Cmd::LoadLayout(name) = &cmd {
            if self
                .manager
                .as_ref()
                .is_some_and(|m| m.editing.is_some() || m.composing(cx))
            {
                return;
            }
            if let Err(message) = self.switch_layout(name, w, cx) {
                if let Some(m) = &mut self.manager {
                    m.message = message;
                } else {
                    self.status = message;
                }
            }
            cx.notify();
            return;
        }
        let Some(m) = &self.manager else { return };
        if matches!(cmd, Cmd::DismissLayouts) {
            let search = m.search_focus;
            self.manager = None;
            if search && self.workspace.search_enabled {
                self.q.update(cx, |q, cx| q.focus(w, cx));
            } else {
                self.focus_document(w, cx);
            }
            cx.notify();
            return;
        }
        if !self.workspace.workspaces || m.composing(cx) {
            return;
        }
        match cmd {
            Cmd::RemoveLayout(name) if m.editing.is_none() => {
                self.edit_named(&name, Operation::Delete, w, cx)
            }
            Cmd::SaveLayout => {
                let _ = self.submit_layout(w, cx);
            }
            _ => return,
        }
        cx.notify();
    }

    fn submit_layout(&mut self, w: &mut Window, cx: &mut Context<Self>) -> vault::Result<String> {
        let result = self.save_named(w, cx);
        if let Some(m) = &mut self.manager {
            m.message = match &result {
                Ok(msg) | Err(msg) => msg.clone(),
            };
            if result.is_ok() {
                let draft = m.editing.take().map(|e| e.draft).unwrap_or_default();
                m.expanded = None;
                m.cursor = None;
                m.name.update(cx, |q, cx| {
                    q.set_value(draft, w, cx);
                    q.focus(w, cx);
                });
            }
        }
        cx.notify();
        result
    }

    fn layout_details(&self, data: &Layout) -> Div {
        let mut details = div().flex().flex_col().gap_1().text_sm();
        let mut paths = Vec::new();
        let panes = preview::panes(data);
        if !panes.is_empty() {
            details = details.child(self.layout_map(&panes));
        }
        let docs = self.layout_documents(data);
        if !data.pages.is_empty() {
            let actions = docs.iter().filter_map(|d| d.page.map(|(_, action)| action));
            let reuse = actions.clone().filter(|a| matches!(a, web::RestorePage::Reuse(_))).count();
            let suspend = actions.filter(|a| *a == web::RestorePage::Suspend).count();
            let skip = data.pages.len() - reuse - suspend;
            let lang = self.appearance.language;
            details = details.child(format!("{} {reuse} · {} {suspend} · {} {skip}",
                lang.text("Открыты", "Open"), lang.text("Без загрузки", "Suspended"),
                lang.text("Будут пропущены", "Skipped")));
        }
        let missing = docs.iter().filter(|doc| !doc.indexed).count()
            + preview::graphs(data).filter(|g| !self.graph_indexed(g)).count();
        if missing > 0 {
            details = details.child(
                div()
                    .text_color(rgb(if self.appearance.light {
                        0xb32d39
                    } else {
                        0xef8991
                    }))
                    .child(format!(
                        "Нет в индексе · {missing}. Проверьте пути перед открытием."
                    )),
            );
        }
        for doc in docs {
            let mut label = doc.detail;
            if !doc.indexed {
                label.insert_str(0, "Нет в индексе · ")
            }
            if doc.detached {
                label.push_str(" · отдельное окно")
            }
            if data.split.is_some() && !doc.groups.is_empty() {
                let names = doc
                    .groups
                    .iter()
                    .map(|&group| panes.iter().find(|p| p.group == group)
                        .map_or(group, |p| p.visual_group).to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                label.push_str(&format!(
                    " · {} {names}",
                    if doc.groups.len() == 1 {
                        "группа"
                    } else {
                        "группы"
                    }
                ));
            }
            paths.push(format!("{label} · {}", doc.path));
        }
        for graph in preview::graphs(data) {
            let mut line = graph.detail();
            if !self.graph_indexed(&graph) {
                line.insert_str(0, "Нет в индексе · ");
            }
            if !self.workspace.graph {
                line.insert_str(0, "Модуль графа отключён · ");
            }
            paths.push(line);
        }
        if !data.query.is_empty() {
            paths.push(format!("Поиск · {}", data.query));
        }
        if paths.is_empty() {
            details = details.child("Нет открытых документов");
        }
        for (i, line) in paths.into_iter().enumerate() {
            details = details.child(
                div()
                    .id(("layout-detail-line", i))
                    .truncate()
                    .child(line.clone())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(line.clone()).build(w, cx)
                    }),
            );
        }
        details
    }

    fn named_rows(&self, m: &Manager, cx: &Context<Self>) -> impl IntoElement {
        let hover = self.selected();
        let mut rows = div()
            .id("layout-list")
            .min_h_0()
            .max_h(px(345.))
            .overflow_y_scroll()
            .track_scroll(&m.list);
        if self.layouts.named.is_empty() {
            rows = rows.child(
                div()
                    .py_2()
                    .text_sm()
                    .child("Сохранённых раскладок пока нет"),
            );
        }
        let q = m.query(cx);
        let mut rank = 0;
        for (i, (name, data)) in self.layouts.named.iter().enumerate() {
            if !preview::matches(name, data, &q) {
                continue;
            }
            let selected = m.cursor == Some(rank);
            rank += 1;
            let expanded = m.expanded.as_ref() == Some(name);
            let source = name.clone();
            let title = div()
                .id(("layout-details", i))
                .when(selected, |d| d.bg(hover))
                .aria_label(format!("Подробности · {name}"))
                .role(Role::Button)
                .flex_1()
                .min_w_0()
                .cursor_pointer()
                .rounded_md()
                .p_1()
                .hover(move |d| d.bg(hover))
                .child(
                    div()
                        .truncate()
                        .child(format!("{} {name}", if expanded { "▾" } else { "▸" })),
                )
                .child(div().text_xs().opacity(0.75).child(
                    match self.layouts.shortcuts.get(name) {
                        Some(keys) => format!("{} · {}", summary(data), crate::hotkeys::display_keys(keys)),
                        None => summary(data),
                    },
                ))
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(m) = &mut s.manager {
                        m.expanded = (!expanded).then(|| source.clone());
                        m.cursor = None;
                        cx.notify();
                    }
                }));
            let mut item = div()
                .flex()
                .flex_col()
                .gap_1()
                .py_1()
                .border_b_1()
                .border_color(hover)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(title)
                        .child(self.btn(
                            95000 + i * 2,
                            "Открыть".into(),
                            Cmd::LoadLayout(name.clone()),
                            cx,
                        )),
                );
            if expanded {
                let mut actions = div().flex().flex_wrap().gap_2().items_center().text_sm();
                for (j, (op, label)) in [
                    (Operation::Rename, "Переименовать"),
                    (Operation::Copy, "Создать копию"),
                    (Operation::Replace, "Заменить текущей раскладкой"),
                ]
                .into_iter()
                .enumerate()
                {
                    let source = name.clone();
                    actions = actions.child(
                        div()
                            .id(("layout-edit", j))
                            .role(Role::Button)
                            .cursor_pointer()
                            .rounded_sm()
                            .text_color(self.accent())
                            .px_1()
                            .py_1()
                            .hover(move |d| d.bg(hover))
                            .child(label)
                            .on_click(
                                cx.listener(move |s, _, w, cx| s.edit_named(&source, op, w, cx)),
                            ),
                    );
                }
                actions = actions.child(self.btn(
                    95001 + i * 2,
                    "Удалить".into(),
                    Cmd::RemoveLayout(name.clone()),
                    cx,
                ));
                item = item.child(actions).child(self.layout_details(data));
            }
            rows = rows.child(item);
        }
        if rank == 0 && !self.layouts.named.is_empty() {
            rows = rows.child(div().py_2().text_sm().child("Раскладки не найдены"))
        }
        rows
    }

    pub(crate) fn manager_view(&self, m: &Manager, cx: &Context<Self>) -> impl IntoElement {
        let edit = m.editing.as_ref();
        let naming = edit.is_none_or(|e| e.op.needs_name());
        let prompt = match edit {
            None => "Сохраните вкладки, окна, панели и поиск для этой папки.".into(),
            Some(e) => match e.op {
                Operation::Rename => format!("Новое название для «{}»", e.source),
                Operation::Copy => format!("Копия сохранённой раскладки «{}»", e.source),
                Operation::Replace => format!(
                    "Заменить «{}» текущим расположением вкладок и окон? Старая раскладка будет перезаписана.",
                    e.source
                ),
                Operation::Delete => format!(
                    "Удалить раскладку «{}»? Все документы останутся на месте.",
                    e.source
                ),
            },
        };
        let mut form = div().flex().items_center().gap_2();
        if naming {
            form = form.child(div().flex_1().min_w_0().child(Input::new(&m.name)));
        }
        if edit.is_some() {
            form = form.child(
                div()
                    .id("layout-edit-cancel")
                    .role(Role::Button)
                    .cursor_pointer()
                    .p_1()
                    .child("Отмена")
                    .on_click(cx.listener(|s, _, w, cx| s.cancel_named(w, cx))),
            );
        }
        if naming {
            form = form.child(self.btn(
                94001,
                edit.map_or("Сохранить", |e| e.op.label()).into(),
                Cmd::SaveLayout,
                cx,
            ));
        } else if let Some(edit) = edit {
            let key = edit.source.clone();
            let op = edit.op;
            form = form.child(
                div()
                    .id("layout-commit")
                    .role(Role::Button)
                    .cursor_pointer()
                    .p_1()
                    .text_color(self.accent())
                    .child(op.label())
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.manager
                            .as_ref()
                            .and_then(|m| m.editing.as_ref())
                            .is_some_and(|e| e.source == key && e.op == op)
                        {
                            s.manage(Cmd::SaveLayout, w, cx);
                        }
                    })),
            );
        }
        let mut panel = div()
            .id("layout-manager")
            .occlude()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(620.))
            .max_w(relative(0.94))
            .max_h_full()
            .bg(self.panel())
            .border_1()
            .border_color(self.selected())
            .shadow_lg()
            .rounded_lg()
            .p_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_lg().child("Рабочие пространства"))
                    .child(self.btn(94000, "Закрыть".into(), Cmd::DismissLayouts, cx)),
            )
            .child(prompt)
            .child(form);
        if !m.message.is_empty() {
            panel = panel.child(div().text_color(self.accent()).child(m.message.clone()));
        }
        if let Some(edit) = edit {
            let mut review = div().flex().flex_col().gap_1();
            if edit.op == Operation::Replace {
                review = review.child(div().text_sm().child(if edit.changes.is_empty() {
                    "Документы и графы не изменятся"
                } else {
                    "Изменения в раскладке · файлы останутся на диске"
                }));
                for (i, change) in edit.changes.iter().enumerate() {
                    let caption = change.caption();
                    review = review.child(
                        div()
                            .id(("layout-diff", i))
                            .truncate()
                            .text_sm()
                            .child(caption.clone())
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(caption.clone()).build(w, cx)
                            }),
                    );
                }
                review = review.child(div().text_xs().pt_2().child("Сохранённая раскладка"));
            }
            panel = panel
                .child(div().text_xs().child(summary(&edit.before)))
                .child(
                    div()
                        .id("layout-review")
                        .min_h_0()
                        .max_h(px(260.))
                        .overflow_y_scroll()
                        .child(review.child(self.layout_details(&edit.before))),
                );
        } else {
            panel = panel
                .child(Input::new(&m.filter))
                .child(self.named_rows(m, cx));
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(65.))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x08071066))
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            if s.manager.as_ref().is_some_and(|m| m.editing.is_some()) {
                                s.cancel_named(w, cx);
                            } else {
                                s.manage(Cmd::DismissLayouts, w, cx);
                            }
                        }),
                    ),
            )
            .child(panel)
    }
}
