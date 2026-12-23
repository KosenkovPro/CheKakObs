use super::*;
use vault::{MarkChange, MarkItem};

#[derive(Clone)]
pub(super) enum Action {
    Rename(MarkItem),
    Fold(MarkItem),
    Remove(MarkItem),
    Choose(Option<u64>),
    Apply,
    Cancel,
}

pub(super) struct Edit {
    pub input: Entity<InputState>,
    pub key: Option<MarkItem>,
    pub title: String,
    pub removing: bool,
    pub items: Vec<MarkItem>,
    pub parent: Option<u64>,
    pub error: String,
    scroll: ScrollHandle,
    rows: Vec<vault::MarkRow>,
}

impl Edit {
    pub fn step(&mut self, down: bool) {
        let groups = std::iter::once(None)
            .chain(self.rows.iter().filter_map(|row| match row.item {
                MarkItem::Group(id) => Some(Some(id)),
                _ => None,
            }))
            .collect::<Vec<_>>();
        let current = groups
            .iter()
            .position(|id| *id == self.parent)
            .unwrap_or_default();
        let next = if down {
            (current + 1).min(groups.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        self.parent = groups[next];
        self.scroll.scroll_to_item(next);
        self.error.clear();
    }
}

#[derive(Clone)]
pub(super) struct Drag {
    pub item: MarkItem,
    pub label: String,
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .max_w(px(260.))
            .truncate()
            .child(self.label.clone())
    }
}
impl Desk {
    pub(super) fn organize_marks(&mut self, change: MarkChange, cx: &mut Context<Self>) {
        if !self.workspace.bookmarks_enabled {
            return;
        }
        let mut next = self.workspace.clone();
        let result = next
            .organize(change)
            .and_then(|_| self.v.save_workspace(&self.workspace, &next));
        match result {
            Ok(()) => {
                self.workspace = next;
                self.mark_edit = None;
                self.status = "Закладки обновлены".into();
            }
            Err(e) => {
                if let Some(edit) = self.mark_edit.as_mut() {
                    edit.error = e.clone();
                }
                self.status = e;
            }
        }
        cx.notify();
    }
    pub(super) fn place_marks(
        &mut self,
        mut items: Vec<MarkItem>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.workspace.mark_rows();
        let existing = rows
            .iter()
            .map(|r| &r.item)
            .collect::<std::collections::BTreeSet<_>>();
        let key = if items.len() == 1 && existing.contains(&items[0]) {
            Some(items[0].clone())
        } else {
            None
        };
        if items.len() > 1 {
            let mut seen = std::collections::BTreeSet::new();
            items.retain(|i| !existing.contains(i) && seen.insert(i.clone()));
        }
        if items.is_empty() {
            self.status = "Нет новых закладок".into();
            return;
        }
        self.start_mark_edit(key, items, false, w, cx)
    }
    pub(super) fn edit_mark(
        &mut self,
        key: Option<MarkItem>,
        removing: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = key.iter().filter(|k| !k.group()).cloned().collect();
        if key.is_none() {
            self.bookmarks = true;
            self.left = true;
        }
        self.start_mark_edit(key, items, removing, w, cx)
    }
    fn start_mark_edit(
        &mut self,
        key: Option<MarkItem>,
        items: Vec<MarkItem>,
        removing: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.workspace.mark_rows();
        let title = if let Some(item) = &key {
            let Some(r) = rows.iter().find(|r| r.item == *item) else {
                return;
            };
            r.title.clone()
        } else {
            String::new()
        };
        let parent = key.as_ref().and_then(|k| vault::mark_parent(&rows, k));
        let hint = if items.is_empty() {
            "Название группы"
        } else {
            "Необязательная подпись"
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(hint)
                .default_value(title.clone())
        });
        let focus = !removing && items.len() <= 1;
        self.mark_edit = Some(Edit {
            input: input.clone(),
            key,
            title,
            removing,
            items,
            parent,
            error: String::new(),
            scroll: ScrollHandle::new(),
            rows,
        });
        if focus {
            input.update(cx, |q, cx| {
                q.focus(w, cx);
                q.select_all(w, cx);
            });
        } else {
            self.view_focus.focus(w, cx);
        }
        cx.notify()
    }
    fn remove_mark(&mut self, key: MarkItem, w: &mut Window, cx: &mut Context<Self>) {
        let mut next = self.workspace.clone();
        let removed = match key {
            MarkItem::File(path) => next.bookmarks.remove(&path),
            MarkItem::Target(mark) => next.targets.remove(&mark),
            MarkItem::Group(_) => {
                self.edit_mark(Some(key), true, w, cx);
                return;
            }
        };
        if !removed {
            return;
        }
        next.sync_marks();
        match self.v.save_workspace(&self.workspace, &next) {
            Ok(()) => {
                self.workspace = next;
                self.mark_edit = None;
                self.status = "Закладка удалена".into();
                self.focus_document(w, cx);
            }
            Err(e) => {
                if let Some(edit) = &mut self.mark_edit {
                    edit.error = e.clone();
                }
                self.status = e;
            }
        }
    }
    pub(super) fn change_mark(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Rename(key) => self.edit_mark(Some(key), false, w, cx),
            Action::Fold(key) => self.organize_marks(MarkChange::Fold(key), cx),
            Action::Remove(key) => self.remove_mark(key, w, cx),
            Action::Choose(parent) => {
                if let Some(edit) = &mut self.mark_edit {
                    edit.parent = parent;
                    edit.error.clear();
                }
            }
            Action::Apply => {
                let Some(edit) = self.mark_edit.as_mut() else {
                    return;
                };
                if edit.input.read(cx).is_composing() {
                    return;
                }
                if edit.rows != self.workspace.mark_rows() {
                    edit.error = "Список изменился. Выберите закладку снова".into();
                    return;
                }
                let name = edit.input.read(cx).value().to_string();
                let change = if !edit.items.is_empty() {
                    if edit.key.is_none()
                        && let Err(e) = self.v.check_mark_files(&edit.items)
                    {
                        edit.error = e;
                        return;
                    }
                    MarkChange::Place {
                        items: edit.items.clone(),
                        parent: edit.parent,
                        title: name,
                    }
                } else {
                    match edit.key.clone() {
                        Some(key) if edit.removing => MarkChange::RemoveGroup(key),
                        Some(key) => MarkChange::Rename(key, name),
                        None => MarkChange::NewGroup(name),
                    }
                };
                self.organize_marks(change, cx);
                if self.mark_edit.is_none() {
                    self.selection = Default::default();
                    self.focus_document(w, cx);
                }
            }
            Action::Cancel => {
                self.mark_edit = None;
                self.focus_document(w, cx);
            }
        }
    }
    pub(super) fn mark_form(&self, edit: &Edit, cx: &Context<Self>) -> impl IntoElement {
        let group = edit.items.is_empty();
        let heading = match (group, edit.key.is_some(), edit.removing) {
            (_, _, true) => "Удалить группу?",
            (true, true, _) => "Изменить название группы",
            (true, false, _) => "Новая группа",
            (_, true, _) => "Изменить закладку",
            _ if edit.items.len() > 1 => "Добавить закладки",
            _ => "Добавить закладку",
        };
        let mut form = div()
            .id("edit-bookmark")
            .occlude()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .max_w(px(448.))
            .max_h_full()
            .overflow_y_scroll()
            .bg(self.panel())
            .shadow_lg()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(self.selected())
            .child(div().text_lg().child(heading));
        if edit.removing {
            form = form.child(format!(
                "Группа «{}» и все её закладки будут удалены. Файлы останутся на диске.",
                edit.title
            ));
        } else {
            if !group {
                let target = match edit.items.as_slice() {
                    [MarkItem::File(p)] => p.clone(),
                    [MarkItem::Target(t)] => super::bookmarks::target_label(t),
                    items => format!("Новых закладок · {}", items.len()),
                };
                form = form.child(div().truncate().text_color(self.accent()).child(target));
            }
            if edit.items.len() <= 1 {
                form = form.child(Input::new(&edit.input));
            }
            if !group {
                let option = |id: Option<u64>, text: String| {
                    let selected = edit.parent == id;
                    let choice = div().id(SharedString::from(format!("mark-choice-{id:?}")));
                    #[cfg(all(test, windows))]
                    let choice = choice.when(id.is_some(), |d| {
                        d.relative().child(
                            canvas(
                                |_, _, _| (),
                                |bounds, _, _, _| {
                                    crate::smoke::TREE_POINTS.with_borrow_mut(|points| {
                                        points.insert(80050, bounds.center());
                                    });
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                    });
                    choice
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .when(selected, |d| {
                            d.bg(self.selected()).text_color(self.accent())
                        })
                        .child(
                            div()
                                .truncate()
                                .child(format!("{}  {text}", if selected { "✓" } else { "　" })),
                        )
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.action(Cmd::ManageMark(Action::Choose(id)), w, cx)
                        }))
                };
                let mut options = div()
                    .id("mark-destination")
                    .track_scroll(&edit.scroll)
                    .max_h(px(146.))
                    .overflow_y_scroll()
                    .child(option(None, "Без группы".into()));
                for row in &edit.rows {
                    if let MarkItem::Group(id) = row.item {
                        options = options.child(option(
                            Some(id),
                            format!("{}{}", "　".repeat(row.depth), row.title),
                        ));
                    }
                }
                form = form
                    .child(div().text_xs().child("Группа · ↑ ↓"))
                    .child(options);
            }
        }
        if !edit.error.is_empty() {
            form = form.child(div().text_color(rgb(0xef6374)).child(edit.error.clone()));
        }
        let mut buttons = div().flex().items_center().gap_1();
        if let Some(key) = edit.key.clone().filter(|k| !k.group()) {
            buttons = buttons.child(self.btn(
                80046,
                "Удалить".into(),
                Cmd::ManageMark(Action::Remove(key)),
                cx,
            ));
        }
        form = form.child(
            buttons
                .child(div().flex_1())
                .child(self.btn(80045, "Отмена".into(), Cmd::ManageMark(Action::Cancel), cx))
                .child(
                    div().rounded_md().bg(self.selected()).child(
                        self.btn(
                            80044,
                            if edit.removing {
                                "Удалить"
                            } else {
                                "Сохранить"
                            }
                            .into(),
                            Cmd::ManageMark(Action::Apply),
                            cx,
                        ),
                    ),
                ),
        );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000066))
            .p_4()
            .flex()
            .items_center()
            .justify_center()
            .child(form)
    }
}
