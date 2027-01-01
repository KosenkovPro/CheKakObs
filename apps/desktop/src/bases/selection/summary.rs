use super::*;
use std::sync::Weak;
use vault::bases::{FormulaChange, ViewChange};

pub(in crate::bases) struct Panel {
    focus: FocusHandle,
    draft: Option<Draft>,
    previous: Option<FocusHandle>,
    at: Location,
    generation: Weak<()>,
    stage: Arc<()>,
    owner: embedded::RangeOwner,
    token: String,
    title: String,
    view_menu: bool,
    can_style: bool,
    key: String,
    current: Option<String>,
    custom: Vec<String>,
    formulas: Option<Vec<String>>,
    layout: Option<Layout>,
    filters: Option<FilterDraft>,
    pixels: Option<f32>,
    width: Option<WidthDraft>,
    view_draft: Option<ViewDraft>,
    views: Vec<String>,
    view_index: usize,
    review: Option<DefinitionPlan>,
    evaluation: Option<vault::Result<String>>,
    sample: Option<rename::appearance::Sample>,
    error: Option<String>,
}

impl Panel {
    pub(in crate::bases) fn has_draft(&self) -> bool {
        self.draft.is_some()
            || self.layout.is_some()
            || self.filters.is_some()
            || self.width.is_some()
            || self.view_draft.is_some()
            || self.review.is_some()
    }
}

#[derive(Clone, Copy)]
enum ViewForm {
    New(Option<&'static str>),
    Rename,
    Move,
}
struct ViewDraft {
    form: ViewForm,
    input: Entity<InputState>,
    focus: FocusHandle,
}

struct WidthDraft {
    _watch: Subscription,
    input: Entity<InputState>,
    focus: FocusHandle,
}

struct FilterDraft {
    editor: rename::filters::Editor,
    input: Entity<InputState>,
    focus: FocusHandle,
}

struct Layout {
    titles: rename::titles::Editor,
    style: Option<rename::appearance::Editor>,
    grouping: Option<rename::grouping::Editor>,
    scroll: ScrollHandle,
    columns: vault::bases::Columns,
    dirs: Option<std::collections::BTreeSet<String>>,
    query: Entity<InputState>,
    focus: FocusHandle,
    _watch: Subscription,
}
#[derive(Clone, Copy)]
enum ColumnAction {
    Title(usize, bool),
    ApplyTitle,
    ResetTitle,
    Add(Option<usize>),
    Up(usize),
    Down(usize),
    Remove(usize),
    Reverse(usize),
    Clear,
}
impl Layout {
    fn change(
        &mut self,
        action: ColumnAction,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        use ColumnAction::*;
        match action {
            Title(index, visible) => {
                let key = if visible {
                    self.columns.order.get(index)
                } else {
                    self.columns.titles.keys().nth(index)
                }
                .ok_or("Список изменился")?
                .clone();
                self.titles.begin(&self.columns, key, w, cx);
                return Ok(());
            }
            ApplyTitle => return self.titles.finish(&mut self.columns, true, cx),
            ResetTitle => {
                if let Some(active) = &self.titles.active {
                    active
                        .input
                        .update(cx, |field, cx| field.set_value("", w, cx));
                }
                return Ok(());
            }
            _ => {}
        }
        let keys = &mut self.columns.order;
        let n = keys.len();
        match action {
            Add(index) => {
                let key = match index {
                    Some(i) => self
                        .columns
                        .titles
                        .keys()
                        .nth(i)
                        .cloned()
                        .ok_or("Список изменился")?,
                    None => self.query.read(cx).value().trim().to_owned(),
                };
                if key.is_empty() || key.len() > 1024 || key.chars().any(char::is_control) {
                    return Err("Проверьте ключ свойства".into());
                }
                if keys.contains(&key) {
                    return Err("Свойство уже выбрано".into());
                }
                let limit = if self.dirs.is_some() { 16 } else { 64 };
                if n >= limit {
                    return Err(format!("Можно выбрать до {limit} свойств"));
                }
                self.columns
                    .titles
                    .entry(key.clone())
                    .or_insert_with(|| key.clone());
                keys.push(key);
                self.query
                    .update(cx, |field, cx| field.set_value("", w, cx));
            }
            Up(i) if i > 0 && i < n => keys.swap(i, i - 1),
            Down(i) if i + 1 < n => keys.swap(i, i + 1),
            Remove(i) if i < n && (n > 1 || self.dirs.is_some()) => {
                let key = keys.remove(i);
                if let Some(dirs) = &mut self.dirs {
                    dirs.remove(&key);
                }
            }
            Reverse(i) if i < n => {
                let dirs = self.dirs.as_mut().ok_or("Выберите сортировку")?;
                if !dirs.remove(&keys[i]) {
                    dirs.insert(keys[i].clone());
                }
            }
            Clear if self.dirs.is_some() => {
                keys.clear();
                if let Some(dirs) = &mut self.dirs {
                    dirs.clear();
                }
            }
            _ => return Err("Обновите список свойств".into()),
        }
        Ok(())
    }
}

struct Draft {
    rename: bool,
    existing: Option<String>,
    name: Entity<InputState>,
    expression: Entity<InputState>,
    name_focus: FocusHandle,
    expression_focus: FocusHandle,
}

impl Draft {
    fn composing(&self, cx: &App) -> bool {
        self.name.read(cx).is_composing() || self.expression.read(cx).is_composing()
    }
}

impl Panel {
    pub(super) fn focused(&self, w: &Window) -> bool {
        self.focus.is_focused(w)
            || self
                .view_draft
                .as_ref()
                .is_some_and(|d| d.focus.is_focused(w))
            || self.width.as_ref().is_some_and(|d| d.focus.is_focused(w))
            || self.filters.as_ref().is_some_and(|f| f.focus.is_focused(w))
            || self.layout.as_ref().is_some_and(|l| {
                l.focus.is_focused(w)
                    || l.titles
                        .active
                        .as_ref()
                        .is_some_and(|a| a.focus.is_focused(w))
                    || l.style.as_ref().is_some_and(|s| s.focused(w))
                    || l.grouping.as_ref().is_some_and(|g| g.focused(w))
            })
            || self
                .draft
                .as_ref()
                .is_some_and(|d| d.name_focus.is_focused(w) || d.expression_focus.is_focused(w))
    }
}

#[derive(Clone, Copy)]
enum Action {
    OpenLayout(bool),
    OpenGrouping,
    OpenStyle,
    OpenFilters,
    EditView(ViewForm),
    RemoveView,
    OpenWidth(Option<u16>),
    ResetWidth,
    Change(ColumnAction),
    ReviewLayout,
    Formulas,
    Rename(usize),
    Delete(usize),
    Define(Option<usize>),
    Preview,
    Back,
    Select(usize),
    Remove,
    Save,
}

impl Desk {
    pub(in crate::bases) fn choose_column_summary(
        &mut self,
        at: Location,
        generation: &Weak<()>,
        col: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if at.is_none() {
            self.open_column_summary(generation, col, w, cx);
            return;
        }
        self.embedded_settings(at, generation, Some(col), w, cx);
    }

    pub(in crate::bases) fn embedded_settings(
        &mut self,
        at: Location,
        generation: &Weak<()>,
        col: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = (|| -> vault::Result<Panel> {
            let (view, owner, token) = self.definition_target(at, cx)?;
            if !generation.ptr_eq(&Arc::downgrade(&view.generation)) {
                return Err("Обновите блок".into());
            }
            let doc = view
                .data
                .as_ref()
                .and_then(|d| d.as_ref().ok())
                .ok_or("Обновите базу")?;
            let table = doc.table.as_ref().map_err(Clone::clone)?;
            let (key, title, current, custom) = if let Some(col) = col {
                let key = table.column_key(col).ok_or("Нет столбца")?.to_owned();
                let (rules, custom) = doc.summary_options_at(view.index)?;
                let current = rules.get(&key).cloned();
                (key, table.headers[col].clone(), current, custom)
            } else {
                (
                    String::new(),
                    doc.views
                        .get(view.index)
                        .ok_or("Нет представления")?
                        .clone(),
                    None,
                    Vec::new(),
                )
            };
            Ok(Panel {
                focus: cx.focus_handle(),
                draft: None,
                previous: w.focused(cx),
                stage: Arc::new(()),
                at,
                generation: generation.clone(),
                owner,
                token,
                title,
                current,
                view_menu: col.is_none(),
                can_style: table.presentation != Presentation::Table,
                key,
                custom,
                formulas: None,
                layout: None,
                filters: None,
                pixels: col.and_then(|i| table.widths.get(i).copied()),
                width: None,
                view_draft: None,
                views: doc.views.clone(),
                view_index: view.index,
                review: None,
                evaluation: None,
                sample: None,
                error: None,
            })
        })();
        match result {
            Ok(panel) => {
                if let Some(view) = self.panel_mut(at, generation) {
                    panel.focus.focus(w, cx);
                    view.summary = Some(panel);
                }
            }
            Err(message) => self.status = message,
        }
        cx.notify();
    }

    pub(in crate::bases) fn open_embedded_lanes(
        &mut self,
        at: Location,
        generation: &Weak<()>,
        movement: Option<(usize, usize)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.embedded_settings(at, generation, None, w, cx);
        let Some(panel) = self
            .panel_mut(at, generation)
            .and_then(|v| v.summary.as_ref())
            .filter(|p| p.at == at && p.error.is_none())
        else {
            return;
        };
        let stage = Arc::downgrade(&panel.stage);
        self.summary_action(at, generation, &stage, Action::OpenGrouping, w, cx);
        let Some((from, to)) = movement else {
            return;
        };
        let Some(panel) = self
            .panel_mut(at, generation)
            .and_then(|v| v.summary.as_mut())
            .filter(|p| p.at == at && p.error.is_none())
        else {
            return;
        };
        let Some(group) = panel.layout.as_mut().and_then(|l| l.grouping.as_mut()) else {
            return;
        };
        if let Err(message) = group.reorder_lanes(from, to, w, cx) {
            panel.error = Some(message);
            cx.notify();
            return;
        }
        let stage = Arc::downgrade(&panel.stage);
        self.summary_action(at, generation, &stage, Action::ReviewLayout, w, cx);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(in crate::bases) fn preview_embedded_move(
        &mut self,
        at: Location,
        generation: &Weak<()>,
        order: Vec<String>,
        from: usize,
        to: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.embedded_settings(at, generation, None, w, cx);
        for action in [Action::OpenLayout(false), Action::ReviewLayout] {
            let Some(panel) = self
                .panel_mut(at, generation)
                .and_then(|v| v.summary.as_mut())
                .filter(|p| p.at == at && p.error.is_none())
            else {
                return;
            };
            if matches!(action, Action::ReviewLayout) {
                let Some(layout) = panel.layout.as_mut() else {
                    return;
                };
                let keys = &mut layout.columns.order;
                if *keys != order || from >= keys.len() || to >= keys.len() {
                    return;
                }
                let key = keys.remove(from);
                keys.insert(to, key);
            }
            let stage = Arc::downgrade(&panel.stage);
            self.summary_action(at, generation, &stage, action, w, cx);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(in crate::bases) fn finish_embedded_width(
        &mut self,
        at: Location,
        generation: &Weak<()>,
        col: usize,
        value: u16,
        changed: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.embedded_settings(at, generation, Some(col), w, cx);
        for action in [Action::OpenWidth(Some(value)), Action::ReviewLayout] {
            let Some(p) = self
                .panel_mut(at, generation)
                .and_then(|v| v.summary.as_ref())
            else {
                return;
            };
            if p.at != at || p.error.is_some() {
                return;
            }
            let stage = Arc::downgrade(&p.stage);
            self.summary_action(at, generation, &stage, action, w, cx);
            if !changed {
                break;
            }
        }
    }

    fn summary_action(
        &mut self,
        at: Location,
        generation: &Weak<()>,
        stage: &Weak<()>,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.panel_mut(at, generation) else {
            return;
        };
        if !view
            .summary
            .as_ref()
            .is_some_and(|p| stage.ptr_eq(&Arc::downgrade(&p.stage)) && p.at == at)
        {
            return;
        }
        if view
            .summary
            .as_ref()
            .and_then(|p| p.draft.as_ref())
            .is_some_and(|d| d.composing(cx))
        {
            return;
        }
        if view
            .summary
            .as_ref()
            .and_then(|p| p.layout.as_ref())
            .is_some_and(|l| {
                l.query.read(cx).is_composing()
                    || l.titles.composing(cx)
                    || l.grouping.as_ref().is_some_and(|g| g.composing(cx))
                    || l.style.as_ref().is_some_and(|s| s.composing(cx))
            })
        {
            return;
        }
        if view
            .summary
            .as_ref()
            .and_then(|p| p.filters.as_ref())
            .is_some_and(|f| f.input.read(cx).is_composing())
        {
            return;
        }
        if view
            .summary
            .as_ref()
            .and_then(|p| p.width.as_ref())
            .is_some_and(|d| d.input.read(cx).is_composing())
        {
            return;
        }
        if view
            .summary
            .as_ref()
            .and_then(|p| p.view_draft.as_ref())
            .is_some_and(|d| d.input.read(cx).is_composing())
        {
            return;
        }
        let Some(mut panel) = view.summary.take() else {
            return;
        };
        if matches!(action, Action::Save) && !matches!(panel.evaluation, Some(Ok(_))) {
            view.summary = Some(panel);
            return;
        }
        panel.evaluation = None;
        panel.sample = None;
        cx.notify();
        panel.stage = Arc::new(());
        panel.error = None;
        if matches!(action, Action::Back) {
            if panel.review.take().is_none()
                && panel
                    .layout
                    .as_mut()
                    .and_then(|l| l.titles.active.take())
                    .is_none()
                && panel.draft.take().is_none()
                && panel.formulas.take().is_none()
                && panel.layout.take().is_none()
                && panel.filters.take().is_none()
                && panel.width.take().is_none()
                && panel.view_draft.take().is_none()
            {
                if let Some(previous) = panel.previous {
                    previous.focus(w, cx)
                }
                return;
            }
        } else if let Action::EditView(form) = action {
            let lang = self.appearance.language;
            let name = self
                .definition_target(at, cx)
                .and_then(|(view, owner, token)| {
                    if owner != panel.owner || token != panel.token {
                        return Err("Обновите базу".into());
                    }
                    let doc = view
                        .data
                        .as_ref()
                        .and_then(|d| d.as_ref().ok())
                        .ok_or("Нет базы")?;
                    let kind = match form {
                        ViewForm::Rename => {
                            return doc
                                .views
                                .get(view.index)
                                .cloned()
                                .ok_or("Нет представления".into());
                        }
                        ViewForm::Move => return Ok((view.index + 1).to_string()),
                        ViewForm::New(kind) => kind,
                    };
                    if doc.views.len() >= 128 {
                        return Err("В базе уже 128 представлений".into());
                    }
                    let base = match kind {
                        Some("table") => lang.text("Таблица", "Table"),
                        Some("list") => lang.text("Список", "List"),
                        Some("cards") => lang.text("Карточки", "Cards"),
                        Some("kanban") => lang.text("Канбан", "Kanban"),
                        _ => {
                            return rename::duplicate_title(&doc.views, view.index, lang)
                                .ok_or("Не удалось подобрать имя".into());
                        }
                    };
                    let names: std::collections::BTreeSet<_> =
                        doc.views.iter().map(|n| n.trim().to_lowercase()).collect();
                    (1..=names.len() + 1)
                        .map(|i| {
                            if i == 1 {
                                base.to_owned()
                            } else {
                                format!("{base} {i}")
                            }
                        })
                        .find(|name| !names.contains(&name.to_lowercase()))
                        .ok_or("Не удалось подобрать имя".into())
                });
            match name {
                Ok(name) => {
                    let input = cx.new(|cx| {
                        InputState::new(w, cx)
                            .default_value(name)
                            .placeholder(lang.text("Название представления", "View name"))
                    });
                    panel.view_draft = Some(ViewDraft {
                        form,
                        focus: input.read(cx).focus_handle(cx),
                        input,
                    });
                }
                Err(message) => panel.error = Some(message),
            }
        } else if let Action::OpenWidth(value) = action {
            if let Some(width) = panel.pixels {
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .default_value(value.unwrap_or(width.round() as u16).to_string())
                        .placeholder("196")
                });
                let watch = cx.subscribe(
                    &input,
                    |_, _, event: &gpui_component::input::InputEvent, cx| {
                        if matches!(event, gpui_component::input::InputEvent::Change) {
                            cx.notify();
                        }
                    },
                );
                panel.width = Some(WidthDraft {
                    _watch: watch,
                    focus: input.read(cx).focus_handle(cx),
                    input,
                });
            }
        } else if matches!(action, Action::ResetWidth) {
            if let Some(d) = &panel.width {
                d.input.update(cx, |field, cx| field.set_value("", w, cx));
            }
        } else if matches!(action, Action::OpenFilters) {
            let result = self
                .definition_target(at, cx)
                .and_then(|(view, owner, token)| {
                    if owner != panel.owner || token != panel.token {
                        return Err("Обновите таблицу".into());
                    }
                    view.data
                        .as_ref()
                        .and_then(|d| d.as_ref().ok())
                        .ok_or("Нет базы")?
                        .filters_at(view.index)
                });
            match result {
                Ok(data) => {
                    let input = cx
                        .new(|cx| InputState::new(w, cx).placeholder(r#"file.inFolder("Notes")"#));
                    panel.filters = Some(FilterDraft {
                        editor: rename::filters::Editor::new(data),
                        focus: input.read(cx).focus_handle(cx),
                        input,
                    });
                }
                Err(message) => panel.error = Some(message),
            }
        } else if matches!(
            action,
            Action::OpenLayout(_) | Action::OpenGrouping | Action::OpenStyle
        ) {
            let sort = matches!(action, Action::OpenLayout(true));
            let result = self
                .definition_target(at, cx)
                .and_then(|(view, owner, token)| {
                    if owner != panel.owner || token != panel.token {
                        return Err("Обновите таблицу".into());
                    }
                    let doc = view
                        .data
                        .as_ref()
                        .and_then(|d| d.as_ref().ok())
                        .ok_or("Нет базы")?;
                    if sort {
                        let (columns, dirs) = doc.sorting_at(&view.index)?;
                        Ok((columns, Some(dirs), None, None))
                    } else {
                        let grouping = matches!(action, Action::OpenGrouping)
                            .then(|| {
                                doc.grouping_at(view.index)
                                    .map(|g| (g, doc.group_choices().cloned()))
                            })
                            .transpose()?;
                        let style = matches!(action, Action::OpenStyle)
                            .then(|| doc.appearance_at(view.index))
                            .transpose()?;
                        Ok((doc.columns_at(&view.index)?, None, grouping, style))
                    }
                });
            match result {
                Ok((columns, dirs, grouping, style)) => {
                    let style = match style
                        .map(|a| rename::appearance::Editor::new(a, w, cx))
                        .transpose()
                    {
                        Ok(s) => s,
                        Err(message) => {
                            panel.error = Some(message);
                            if let Some(view) = self.panel_mut(at, generation) {
                                view.summary = Some(panel);
                            }
                            return;
                        }
                    };
                    let grouping = grouping.map(|(value, choices)| {
                        rename::grouping::Editor::new(
                            value,
                            choices,
                            self.appearance.language,
                            w,
                            cx,
                        )
                    });
                    let initial = grouping
                        .as_ref()
                        .map(|g| g.property.clone())
                        .or_else(|| style.as_ref().map(|s| s.text.clone()))
                        .unwrap_or_default();
                    let lang = self.appearance.language;
                    let query = cx.new(|cx| {
                        InputState::new(w, cx).default_value(initial).placeholder(
                            match style.as_ref() {
                                Some(s) if s.cards() => {
                                    lang.text("Свойство обложки", "Cover property")
                                }
                                Some(_) => lang.text("Разделитель", "Separator"),
                                None => lang.text(
                                    "Поиск или ключ свойства",
                                    "Search or enter property key",
                                ),
                            },
                        )
                    });
                    let focus = query.read(cx).focus_handle(cx);
                    let watch = cx.subscribe(
                        &query,
                        |_, _, event: &gpui_component::input::InputEvent, cx| {
                            if matches!(event, gpui_component::input::InputEvent::Change) {
                                cx.notify();
                            }
                        },
                    );
                    panel.layout = Some(Layout {
                        titles: Default::default(),
                        style,
                        grouping,
                        scroll: ScrollHandle::default(),
                        columns,
                        dirs,
                        query,
                        focus,
                        _watch: watch,
                    });
                }
                Err(message) => panel.error = Some(message),
            }
        } else if let Action::Change(change) = action {
            if let Some(layout) = &mut panel.layout {
                panel.error = layout.change(change, w, cx).err();
            }
        } else if matches!(action, Action::Formulas) {
            let result = self
                .definition_target(at, cx)
                .and_then(|(view, owner, token)| {
                    if owner != panel.owner || token != panel.token {
                        return Err("Обновите таблицу".into());
                    }
                    view.data
                        .as_ref()
                        .and_then(|d| d.as_ref().ok())
                        .ok_or("Нет базы")?
                        .base_formulas()
                });
            match result {
                Ok(items) => panel.formulas = Some(items.into_keys().collect()),
                Err(error) => panel.error = Some(error),
            }
        } else if matches!(action, Action::Define(_) | Action::Rename(_)) {
            let rename = matches!(action, Action::Rename(_));
            let index = match action {
                Action::Define(i) => i,
                Action::Rename(i) => Some(i),
                _ => unreachable!(),
            };
            let formula = panel.formulas.is_some();
            let existing = index
                .and_then(|i| panel.formulas.as_ref().unwrap_or(&panel.custom).get(i))
                .cloned();
            let start = (|| -> vault::Result<Draft> {
                let (view, owner, token) = self.definition_target(at, cx)?;
                if owner != panel.owner || token != panel.token {
                    return Err("Обновите таблицу перед правкой".into());
                }
                let doc = view
                    .data
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .ok_or("Нет определения базы")?;
                let initial = match &existing {
                    Some(name) if formula => {
                        doc.base_formulas()?.remove(name).ok_or("Нет формулы")?
                    }
                    Some(name) => doc.summary_definition(name)?,
                    None if index.is_none() => String::new(),
                    _ => return Err("Обновите список сводок".into()),
                };
                let lang = self.appearance.language;
                let name = cx.new(|cx| {
                    InputState::new(w, cx)
                        .default_value(if rename {
                            existing.clone().unwrap_or_default()
                        } else {
                            String::new()
                        })
                        .placeholder(if formula {
                            lang.text("Имя формулы", "Formula name")
                        } else {
                            lang.text("Название сводки", "Summary name")
                        })
                });
                let expression = cx.new(|cx| {
                    InputState::new(w, cx)
                        .default_value(initial)
                        .placeholder(if formula {
                            "file.name"
                        } else {
                            "values.mean().round(2)"
                        })
                });
                Ok(Draft {
                    rename,
                    existing,
                    name_focus: name.read(cx).focus_handle(cx),
                    expression_focus: expression.read(cx).focus_handle(cx),
                    name,
                    expression,
                })
            })();
            match start {
                Ok(draft) => panel.draft = Some(draft),
                Err(message) => panel.error = Some(message),
            }
        } else if matches!(action, Action::Save) {
            let Some(plan) = panel.review.take() else {
                return;
            };
            match self.apply_embedded_edit(&plan, cx) {
                Ok(path) => {
                    self.status = format!(
                        "{} · {path}",
                        if plan.patch.review().removed_view().is_some() {
                            self.appearance
                                .language
                                .text("Представление удалено", "View removed")
                        } else if matches!(
                            panel.view_draft.as_ref().map(|d| d.form),
                            Some(ViewForm::Rename | ViewForm::Move)
                        ) {
                            self.appearance
                                .language
                                .text("Представление обновлено", "View updated")
                        } else if panel.view_draft.is_some() {
                            self.appearance
                                .language
                                .text("Представление добавлено", "View added")
                        } else if panel.width.is_some()
                            || panel.layout.is_some()
                            || panel.filters.is_some()
                        {
                            self.appearance
                                .language
                                .text("Представление обновлено", "View updated")
                        } else if panel.formulas.is_some() {
                            self.appearance
                                .language
                                .text("Формулы обновлены", "Formulas updated")
                        } else {
                            self.appearance
                                .language
                                .text("Сводка сохранена", "Summary saved")
                        }
                    );
                    if let Some(previous) = panel.previous {
                        previous.focus(w, cx)
                    }
                    return;
                }
                Err(message) => panel.error = Some(message),
            }
        } else {
            let functions = &rename::summaries::FUNCTIONS;
            let mut definition = None;
            let name = match action {
                Action::Preview => {
                    let Some(draft) = &panel.draft else { return };
                    definition = Some((
                        draft.expression.read(cx).value().to_string(),
                        draft.existing.is_none(),
                    ));
                    draft
                        .existing
                        .clone()
                        .unwrap_or_else(|| draft.name.read(cx).value().trim().to_owned())
                }
                Action::Select(i) if i < functions.len() => functions[i].0.to_owned(),
                Action::Select(i) => match panel.custom.get(i - functions.len()) {
                    Some(name) => name.clone(),
                    None => return,
                },
                Action::Delete(i) => {
                    match panel.formulas.as_ref().unwrap_or(&panel.custom).get(i) {
                        Some(key) => key.clone(),
                        None => return,
                    }
                }
                Action::Remove | Action::ReviewLayout | Action::RemoveView => String::new(),
                _ => return,
            };
            let result = self
                .definition_target(at, cx)
                .and_then(|(_, owner, token)| {
                    if owner != panel.owner || token != panel.token {
                        return Err("Обновите таблицу перед правкой".into());
                    }
                    if matches!(action, Action::RemoveView) {
                        return self.plan_view_change(at, ViewChange::Remove, cx);
                    }
                    if let Some(d) = &panel.view_draft {
                        let text = d.input.read(cx).value();
                        let change = match d.form {
                            ViewForm::New(kind) => ViewChange::Add { name: &text, kind },
                            ViewForm::Rename => ViewChange::Rename(&text),
                            ViewForm::Move => ViewChange::Move(
                                text.trim()
                                    .parse::<usize>()
                                    .ok()
                                    .and_then(|i| i.checked_sub(1))
                                    .ok_or("Укажите номер позиции начиная с 1")?,
                            ),
                        };
                        return self.plan_view_change(at, change, cx);
                    }
                    if let Some(d) = &panel.width {
                        let text = d.input.read(cx).value();
                        let pixels = if text.trim().is_empty() {
                            None
                        } else {
                            Some(
                                text.trim()
                                    .parse::<u16>()
                                    .map_err(|_| "Укажите целое число от 48 до 4096")?,
                            )
                        };
                        return self.plan_view_width(at, &panel.key, pixels, cx);
                    }
                    if let Some(f) = &panel.filters {
                        if !f.input.read(cx).value().trim().is_empty() {
                            return Err("Примените введённое выражение или очистите поле".into());
                        }
                        return self.plan_view_filters(at, &f.editor.data, cx);
                    }
                    if let Some(layout) = &panel.layout {
                        if let Some(style) = &layout.style {
                            let next = style.settings(&layout.query.read(cx).value(), cx)?;
                            return self.plan_view_appearance(at, &next, cx);
                        }
                        if let Some(g) = &layout.grouping {
                            let next = g.settings(&layout.query.read(cx).value(), cx)?;
                            return self.plan_view_grouping(at, &next, cx);
                        }
                        return self.plan_view_columns(
                            at,
                            &layout.columns.order,
                            layout.dirs.as_ref(),
                            &layout.titles.changes,
                            cx,
                        );
                    }
                    if panel.formulas.is_some() {
                        let new_name;
                        let change = match (&panel.draft, &definition, action) {
                            (None, None, Action::Delete(_)) => FormulaChange::Remove,
                            (Some(d), _, Action::Preview) if d.rename => {
                                new_name = d.name.read(cx).value();
                                FormulaChange::Rename(new_name.trim())
                            }
                            (_, Some((expr, true)), Action::Preview) => FormulaChange::Create(expr),
                            (_, Some((expr, false)), Action::Preview) => FormulaChange::Edit(expr),
                            _ => return Err("Выберите действие с формулой".into()),
                        };
                        return self.plan_named_formula(at, &name, change, cx);
                    }
                    if let (None, Action::Delete(_)) = (&panel.draft, action) {
                        return self.plan_summary_name(at, &name, None, cx);
                    }
                    if let Some(draft) = &panel.draft
                        && draft.rename
                        && matches!(action, Action::Preview)
                    {
                        return self.plan_summary_name(
                            at,
                            &name,
                            Some(draft.name.read(cx).value().trim()),
                            cx,
                        );
                    }
                    let change = definition
                        .as_ref()
                        .map(|(expr, create)| (expr.as_str(), *create));
                    self.plan_column_summary(at, &panel.key, &name, change, cx)
                });
            match result {
                Ok(plan) => {
                    let evaluate = plan.inspected_job();
                    let vault = self.v.clone();
                    let ticket = Arc::downgrade(&panel.stage);
                    let cancel = ticket.clone();
                    let generation = generation.clone();
                    let task = cx
                        .background_executor()
                        .spawn(async move { evaluate(&vault, &|| cancel.strong_count() == 0) });
                    cx.spawn(async move |this, cx| {
                        let result = task.await;
                        let _ = this.update(cx, |desk, cx| {
                            let lang = desk.appearance.language;
                            if let Some(view) = desk.panel_mut(at, &generation)
                                && let Some(p) = view.summary.as_mut()
                                && ticket.ptr_eq(&Arc::downgrade(&p.stage))
                            {
                                p.evaluation = Some(result.map(|(mut report, sample, links)| {
                                    if let Some(links) = links {
                                        report.push_str("\n\n");
                                        report.push_str(&links.summary_in(lang));
                                        report.push_str(lang.text(
                                            "\nСсылки не будут переписаны.",
                                            "\nLinks will stay unchanged.",
                                        ));
                                    }
                                    if let Some(path) = sample.as_ref().and_then(|s| s.image()) {
                                        let mut paths = vec![path.to_owned()];
                                        paths.extend(
                                            view.images
                                                .iter()
                                                .filter(|v| v.as_str() != path)
                                                .take(31)
                                                .cloned(),
                                        );
                                        view.images = Arc::new(paths);
                                    }
                                    p.sample = sample;
                                    report
                                }));
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                    panel.review = Some(plan);
                }
                Err(message) => panel.error = Some(message),
            }
        }
        if let Some(view) = self.panel_mut(at, generation) {
            if panel.review.is_none()
                && let Some(d) = &panel.view_draft
            {
                d.input.update(cx, |field, cx| field.focus(w, cx));
            } else if panel.review.is_none()
                && let Some(d) = &panel.width
            {
                d.input.update(cx, |field, cx| field.focus(w, cx));
            } else if panel.review.is_none()
                && let Some(f) = &panel.filters
            {
                f.input.update(cx, |field, cx| field.focus(w, cx));
            } else if panel.review.is_none()
                && let Some(layout) = &panel.layout
            {
                let field = layout
                    .titles
                    .active
                    .as_ref()
                    .map(|a| &a.input)
                    .unwrap_or(&layout.query);
                field.update(cx, |field, cx| field.focus(w, cx));
            } else if panel.review.is_none()
                && let Some(draft) = &panel.draft
            {
                let field = if draft.rename
                    || (draft.existing.is_none() && draft.name.read(cx).value().trim().is_empty())
                {
                    &draft.name
                } else {
                    &draft.expression
                };
                field.update(cx, |field, cx| field.focus(w, cx));
            } else {
                panel.focus.focus(w, cx);
            }
            view.summary = Some(panel);
        }
    }

    pub(in crate::bases) fn summary_panel(
        &self,
        view: &View,
        p: &Panel,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let tint = self.selected();
        let hover = self.chrome_hover();
        let at = p.at;
        let column_sample = || -> Option<Div> {
            let draft = p.width.as_ref()?;
            let text = draft.input.read(cx).value();
            let pixels = if text.trim().is_empty() {
                196
            } else {
                text.trim()
                    .parse::<u16>()
                    .ok()
                    .filter(|v| (48..=4096).contains(v))?
            };
            let table = view.data.as_ref()?.as_ref().ok()?.table.as_ref().ok()?;
            let col =
                (0..table.headers.len()).find(|&i| table.column_key(i) == Some(p.key.as_str()))?;
            let cell = |text: &str| {
                div()
                    .w(px(f32::from(pixels)))
                    .flex_none()
                    .px_3()
                    .py_2()
                    .truncate()
                    .border_r_1()
                    .border_b_1()
                    .border_color(tint)
                    .child(text.to_owned())
            };
            let mut sample = div()
                .flex()
                .flex_col()
                .items_start()
                .child(cell(&p.title).font_weight(FontWeight::SEMIBOLD).bg(tint));
            for row in table.rows.iter().skip(view.offset).take(3) {
                sample = sample.child(cell(row.cells.get(col)?));
            }
            Some(sample)
        };
        let button = |id: usize, label: String, action: Action, active: bool| {
            let generation = p.generation.clone();
            let stage = Arc::downgrade(&p.stage);
            div()
                .id(("summary-action", id))
                .role(Role::Button)
                .aria_label(label.clone())
                .cursor_pointer()
                .px_2()
                .py_1()
                .rounded_md()
                .when(active, |d| d.bg(tint))
                .hover(move |d| d.bg(hover))
                .child(label)
                .on_click(cx.listener(move |desk, _, w, cx| {
                    cx.stop_propagation();
                    desk.summary_action(at, &generation, &stage, action, w, cx)
                }))
        };
        let mut content = div()
            .id(if p.review.is_some() {
                "summary-review"
            } else {
                "summary-choices"
            })
            .flex_1()
            .min_h_0()
            .overflow_scroll();
        let mut footer = div().flex().flex_wrap().gap_2().child(button(
            0,
            if p.review.is_some()
                && (p.draft.is_some()
                    || p.filters.is_some()
                    || p.layout.is_some()
                    || p.width.is_some()
                    || p.view_draft.is_some())
            {
                lang.text("К вводу", "Back to editing")
            } else if p.review.is_some()
                || p.draft.is_some()
                || p.formulas.is_some()
                || p.layout.is_some()
                || p.filters.is_some()
                || p.width.is_some()
                || p.view_draft.is_some()
            {
                lang.text("К выбору", "Back")
            } else {
                lang.text("Отмена", "Cancel")
            }
            .to_owned(),
            Action::Back,
            false,
        ));
        if let Some(plan) = &p.review {
            let review = plan.patch.review();
            let route = p
                .owner
                .route
                .iter()
                .map(|(path, _)| path.as_str())
                .collect::<Vec<_>>()
                .join(" → ");
            content = content
                .child(div().child(route))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(plan.patch.path().to_owned()),
                )
                .when_some(review.removed_view(), |d, removed| {
                    d.child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(lang.text("Будет удалено представление", "View to be removed")),
                    )
                    .child(
                        div()
                            .map(crate::fonts::code_style)
                            .child(removed.to_owned()),
                    )
                })
                .child(div().child(review.before().to_owned()))
                .child(div().child("↓"))
                .child(div().child(review.after().to_owned()))
                .when_some(column_sample(), |d, sample| d.child(sample))
                .when_some(p.sample.as_ref(), |d, sample| d.child(sample.render(self)))
                .child(
                    div().py_1().child(match &p.evaluation {
                        None => lang
                            .text("Пересчёт представлений…", "Recalculating views…")
                            .to_owned(),
                        Some(Ok(report)) => report.clone(),
                        Some(Err(message)) => format!(
                            "{} · {message}",
                            lang.text("Ошибка расчёта", "Evaluation failed")
                        ),
                    }),
                )
                .child(div().child(format!(
                    "{} · {:?}",
                    lang.text("Дополнительные поля", "Additional fields"),
                    review.fields()
                )))
                .child(
                    div()
                        .map(crate::fonts::code_style)
                        .child(review.preview().to_owned()),
                );
            if matches!(p.evaluation, Some(Ok(_))) {
                footer = footer.child(button(
                    1,
                    if review.removed_view().is_some() {
                        lang.text(
                            "Поля проверены. Удалить представление",
                            "Fields reviewed. Delete view",
                        )
                    } else {
                        lang.text("Поля проверены. Сохранить", "Fields reviewed. Save")
                    }
                    .into(),
                    Action::Save,
                    true,
                ));
            }
        } else if let Some(draft) = &p.draft {
            if p.formulas.is_some() {
                if let Some(existing) = &draft.existing {
                    content = content.child(div().child(format!("formula.{existing}")));
                }
                if draft.rename || draft.existing.is_none() {
                    content = content
                        .child(div().child(if draft.rename {
                            lang.text("Новое имя", "New name")
                        } else {
                            lang.text("Новый столбец", "New column")
                        }))
                        .child(Input::new(&draft.name));
                }
                if !draft.rename {
                    content = content
                        .child(div().py_1().child(lang.text("Выражение", "Expression")))
                        .child(Input::new(&draft.expression));
                }
            } else if draft.rename {
                content = content
                    .child(format!(
                        "{} · {}",
                        lang.text(
                            "Переименовать во всех представлениях",
                            "Rename in all views"
                        ),
                        draft.existing.as_deref().unwrap_or_default()
                    ))
                    .child(Input::new(&draft.name));
            } else {
                if let Some(existing) = &draft.existing {
                    content=content.child(div().child(format!("{} · {existing}",lang.text("Общая сводка","Shared summary"))))
                    .child(div().py_1().child(lang.text("Правка изменит все столбцы, использующие эту сводку, и назначит её выбранному столбцу.","This updates every use of this summary and assigns it to the selected column.")));
                } else {
                    content = content.child(Input::new(&draft.name));
                }
                content = content
                    .child(div().py_1().child(lang.text(
                        "Выражение для списка values",
                        "Expression for the values list",
                    )))
                    .child(Input::new(&draft.expression));
            }
            footer = footer.child(button(
                1,
                lang.text("Проверить изменение", "Review change").into(),
                Action::Preview,
                true,
            ));
        } else if let Some(d) = &p.view_draft {
            let description = match d.form {
                ViewForm::New(Some("cards")) => lang.text("Новые карточки", "New cards"),
                ViewForm::New(Some("kanban")) => lang.text("Новая доска", "New board"),
                ViewForm::New(Some("list")) => lang.text("Новый список", "New list"),
                ViewForm::New(Some(_)) => lang.text("Новая таблица", "New table"),
                ViewForm::New(None) => {
                    lang.text("Копия текущего представления", "Duplicate current view")
                }
                ViewForm::Rename => lang.text("Новое название", "New name"),
                ViewForm::Move => lang.text(
                    "Номер новой позиции, начиная с 1",
                    "New position, starting at 1",
                ),
            };
            content = content
                .child(div().py_1().child(description))
                .child(Input::new(&d.input))
                .child(div().py_1().child(
                    if matches!(d.form, ViewForm::Move | ViewForm::Rename) {
                        lang.text(
                            "Ссылки на файл базы останутся без изменений.",
                            "Links to the base file will stay unchanged.",
                        )
                    } else if matches!(d.form, ViewForm::New(Some(_))) {
                        lang.text(
                            "Первое свойство — имя файла. Общие фильтры базы сохраняются.",
                            "The first property is the file name. Shared filters still apply.",
                        )
                    } else {
                        lang.text(
                            "Проверьте настройки и дополнительные поля копии перед сохранением.",
                            "Review the copied settings and additional fields before saving.",
                        )
                    },
                ));
            if matches!(d.form, ViewForm::Move) {
                for (i, name) in p.views.iter().enumerate() {
                    content = content.child(
                        div()
                            .when(i == p.view_index, |d| d.bg(tint))
                            .child(format!("{} · {name}", i + 1)),
                    );
                }
            }
            footer = footer.child(button(
                1,
                lang.text("Проверить изменение", "Review change").into(),
                Action::ReviewLayout,
                true,
            ));
        } else if let Some(d) = &p.width {
            content = content
                .child(div().py_1().child(format!(
                    "{} · {} px",
                    lang.text("Текущая ширина", "Current width"),
                    p.pixels.unwrap_or(196.)
                )))
                .child(Input::new(&d.input))
                .child(div().py_1().child(lang.text(
                    "48–4096 px. Пустое поле возвращает стандартную ширину 196 px.",
                    "48–4096 px. Leave empty to restore the default 196 px.",
                )))
                .when_some(column_sample(), |d, sample| d.child(sample));
            footer = footer
                .child(button(
                    2,
                    lang.text("По умолчанию", "Reset to default").into(),
                    Action::ResetWidth,
                    false,
                ))
                .child(button(
                    1,
                    lang.text("Проверить изменение", "Review change").into(),
                    Action::ReviewLayout,
                    true,
                ));
        } else if let Some(filters) = &p.filters {
            let ticket = Arc::downgrade(&p.stage);
            let generation = p.generation.clone();
            let controls = self.filter_controls(&filters.editor, cx, move |desk, op, w, cx| {
                let Some(panel) = desk
                    .panel_mut(at, &generation)
                    .and_then(|v| v.summary.as_mut())
                else {
                    return;
                };
                if panel.at != at
                    || panel.review.is_some()
                    || !ticket.ptr_eq(&Arc::downgrade(&panel.stage))
                {
                    return;
                }
                let Some(f) = &mut panel.filters else {
                    return;
                };
                if f.input.read(cx).is_composing() {
                    return;
                }
                match f.editor.apply(op, &f.input.read(cx).value()) {
                    Ok(next) => {
                        panel.error = None;
                        panel.stage = Arc::new(());
                        f.input.update(cx, |field, cx| {
                            if let Some(text) = next {
                                field.set_value(text, w, cx);
                            }
                            field.focus(w, cx);
                        });
                    }
                    Err(message) => panel.error = Some(message),
                }
                cx.notify();
            });
            content = content
                .flex()
                .flex_col()
                .gap_1()
                .child(Input::new(&filters.input))
                .child(controls);
            footer = footer.child(button(
                1,
                lang.text("Проверить изменение", "Review change").into(),
                Action::ReviewLayout,
                true,
            ));
        } else if let Some(active) = p.layout.as_ref().and_then(|l| l.titles.active.as_ref()) {
            content=content.child(div().py_1().child(format!("{} · {}",lang.text("Подпись свойства","Display name"),active.key)))
                .child(div().py_1().child(format!("{} · {}",lang.text("По умолчанию","Default"),vault::bases::Columns::default_title(&active.key))))
                .child(Input::new(&active.input))
                .child(div().py_1().child(lang.text("Подпись изменится во всей базе. Ключ свойства в заметках и формулах сохранится.","The display name applies across this base. Notes and formulas retain the property key.")));
            footer = footer
                .child(button(
                    2,
                    lang.text("По умолчанию", "Reset to default").into(),
                    Action::Change(ColumnAction::ResetTitle),
                    false,
                ))
                .child(button(
                    1,
                    lang.text("Применить к черновику", "Apply to draft").into(),
                    Action::Change(ColumnAction::ApplyTitle),
                    true,
                ));
        } else if let Some(layout) = &p.layout
            && let Some(style) = &layout.style
        {
            let ticket = Arc::downgrade(&p.stage);
            let generation = p.generation.clone();
            let controls = self.appearance_controls(
                &layout.query,
                &layout.scroll,
                style,
                &layout.columns,
                cx,
                move |desk, action, w, cx| {
                    let Some(panel) = desk
                        .panel_mut(at, &generation)
                        .and_then(|v| v.summary.as_mut())
                    else {
                        return;
                    };
                    if panel.at != at
                        || panel.review.is_some()
                        || !ticket.ptr_eq(&Arc::downgrade(&panel.stage))
                    {
                        return;
                    }
                    let Some(l) = &mut panel.layout else {
                        return;
                    };
                    let Some(editor) = &mut l.style else {
                        return;
                    };
                    if l.query.read(cx).is_composing() || editor.composing(cx) {
                        return;
                    }
                    editor.change(&l.query, action, w, cx);
                    panel.error = None;
                    panel.stage = Arc::new(());
                    cx.notify();
                },
            );
            content = content
                .flex()
                .flex_col()
                .gap_1()
                .child(if style.cards() {
                    lang.text("Свойство обложки", "Cover property")
                } else {
                    lang.text("Разделитель", "Separator")
                })
                .child(Input::new(&layout.query))
                .child(controls);
            footer = footer.child(button(
                1,
                lang.text("Проверить изменение", "Review change").into(),
                Action::ReviewLayout,
                true,
            ));
        } else if let Some(layout) = &p.layout
            && let Some(g) = &layout.grouping
        {
            let ticket = Arc::downgrade(&p.stage);
            let generation = p.generation.clone();
            let controls = self.grouping_controls(
                &layout.query,
                &layout.scroll,
                g,
                &layout.columns,
                cx,
                move |desk, action, w, cx| {
                    let Some(panel) = desk
                        .panel_mut(at, &generation)
                        .and_then(|v| v.summary.as_mut())
                    else {
                        return;
                    };
                    if panel.at != at
                        || panel.review.is_some()
                        || !ticket.ptr_eq(&Arc::downgrade(&panel.stage))
                    {
                        return;
                    }
                    let Some(l) = &mut panel.layout else {
                        return;
                    };
                    let Some(editor) = &mut l.grouping else {
                        return;
                    };
                    if l.query.read(cx).is_composing() || editor.composing(cx) {
                        return;
                    }
                    editor.change(&l.query, action, w, cx);
                    panel.error = None;
                    panel.stage = Arc::new(());
                    cx.notify();
                },
            );
            content = content
                .flex()
                .flex_col()
                .gap_1()
                .child(lang.text("Ключ группировки", "Group by property"))
                .child(Input::new(&layout.query))
                .child(controls);
            footer = footer.child(button(
                1,
                lang.text("Проверить изменение", "Review change").into(),
                Action::ReviewLayout,
                true,
            ));
        } else if let Some(layout) = &p.layout {
            use ColumnAction::*;
            let cols = &layout.columns;
            let sort = layout.dirs.is_some();
            let n = cols.order.len();
            content = content
                .child(Input::new(&layout.query))
                .child(div().py_1().child(format!(
                    "{} · {n}/{}",
                    if sort {
                        lang.text("Приоритет сверху вниз", "Priority from top")
                    } else {
                        lang.text("Видимые столбцы", "Visible columns")
                    },
                    if sort { 16 } else { 64 }
                )));
            let caption = |key: &String| match cols.titles.get(key) {
                Some(title) if title != key => format!("{title} · {key}"),
                _ => key.clone(),
            };
            for (i, key) in cols.order.iter().enumerate() {
                let id = 4 + i * 4;
                let mut row = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(div().flex_1().child(caption(key)));
                if !sort {
                    row = row.child(button(
                        id,
                        lang.text("Подпись…", "Display name…").into(),
                        Action::Change(Title(i, true)),
                        layout.titles.changes.contains_key(key),
                    ));
                }
                if let Some(dirs) = &layout.dirs {
                    row = row.child(button(
                        id,
                        if dirs.contains(key) {
                            lang.text("По убыванию", "Descending")
                        } else {
                            lang.text("По возрастанию", "Ascending")
                        }
                        .into(),
                        Action::Change(Reverse(i)),
                        false,
                    ));
                }
                if i > 0 {
                    row = row.child(button(id + 1, "↑".into(), Action::Change(Up(i)), false));
                }
                if i + 1 < n {
                    row = row.child(button(id + 2, "↓".into(), Action::Change(Down(i)), false));
                }
                if n > 1 || sort {
                    row = row.child(button(
                        id + 3,
                        if sort {
                            lang.text("Убрать", "Remove")
                        } else {
                            lang.text("Скрыть", "Hide")
                        }
                        .into(),
                        Action::Change(Remove(i)),
                        false,
                    ));
                }
                content = content.child(row);
            }
            let query = layout.query.read(cx).value();
            let needle = query.trim().to_lowercase();
            content = content.child(
                div()
                    .py_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(lang.text("Доступные свойства", "Available properties")),
            );
            if !needle.is_empty() && !cols.titles.contains_key(query.trim()) {
                content = content.child(button(
                    3,
                    format!("+ {}", query.trim()),
                    Action::Change(Add(None)),
                    false,
                ));
            }
            for (i, (key, _)) in cols
                .titles
                .iter()
                .enumerate()
                .filter(|(_, (k, t))| {
                    !cols.order.contains(k)
                        && (needle.is_empty()
                            || k.to_lowercase().contains(&needle)
                            || t.to_lowercase().contains(&needle))
                })
                .take(100)
            {
                let id = 4 + n * 4 + i * 2;
                let mut row = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(button(
                        id,
                        format!("+ {}", caption(key)),
                        Action::Change(Add(Some(i))),
                        false,
                    ));
                if !sort {
                    row = row.child(button(
                        id + 1,
                        lang.text("Подпись…", "Display name…").into(),
                        Action::Change(Title(i, false)),
                        layout.titles.changes.contains_key(key),
                    ));
                }
                content = content.child(row);
            }
            if sort && n > 0 {
                footer = footer.child(button(
                    2,
                    lang.text("Очистить", "Clear").into(),
                    Action::Change(Clear),
                    false,
                ));
            }
            footer = footer.child(button(
                1,
                lang.text("Проверить изменение", "Review change").into(),
                Action::ReviewLayout,
                true,
            ));
        } else if let Some(names) = &p.formulas {
            if names.is_empty() {
                content = content.child(lang.text(
                    "В этой базе пока нет формул",
                    "No formulas in this base yet",
                ));
            }
            for (i, name) in names.iter().enumerate() {
                content = content.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .items_center()
                        .child(button(
                            3 + i * 3,
                            name.clone(),
                            Action::Define(Some(i)),
                            p.key == format!("formula.{name}"),
                        ))
                        .child(button(
                            4 + i * 3,
                            lang.text("Переименовать…", "Rename…").into(),
                            Action::Rename(i),
                            false,
                        ))
                        .child(button(
                            5 + i * 3,
                            lang.text("Удалить…", "Delete…").into(),
                            Action::Delete(i),
                            false,
                        )),
                );
            }
            footer = footer.child(button(
                1,
                lang.text("Добавить формулу…", "Add formula…").into(),
                Action::Define(None),
                true,
            ));
        } else {
            let first = 3 + rename::summaries::FUNCTIONS.len() + 4 * p.custom.len();
            content = content.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(button(
                        first + 1,
                        if p.can_style {
                            lang.text("Свойства…", "Properties…")
                        } else {
                            lang.text("Столбцы…", "Columns…")
                        }
                        .into(),
                        Action::OpenLayout(false),
                        false,
                    ))
                    .child(button(
                        first + 4,
                        lang.text("Фильтры…", "Filters…").into(),
                        Action::OpenFilters,
                        false,
                    ))
                    .child(button(
                        first + 3,
                        lang.text("Группировка и лимит…", "Grouping and limit…")
                            .into(),
                        Action::OpenGrouping,
                        false,
                    ))
                    .child(button(
                        first + 2,
                        lang.text("Сортировка…", "Sort…").into(),
                        Action::OpenLayout(true),
                        false,
                    ))
                    .child(button(
                        first,
                        lang.text("Формулы…", "Formulas…").into(),
                        Action::Formulas,
                        false,
                    )),
            );
            if p.can_style {
                content = content.child(button(
                    first + 5,
                    lang.text("Оформление…", "Appearance…").into(),
                    Action::OpenStyle,
                    false,
                ));
            }
            if p.view_menu {
                let mut manage = div().flex().flex_wrap().gap_1().child(button(
                    first + 11,
                    lang.text("Переименовать…", "Rename…").into(),
                    Action::EditView(ViewForm::Rename),
                    false,
                ));
                if p.views.len() > 1 {
                    manage = manage
                        .child(button(
                            first + 12,
                            lang.text("Переместить…", "Move…").into(),
                            Action::EditView(ViewForm::Move),
                            false,
                        ))
                        .child(button(
                            first + 13,
                            lang.text("Удалить представление…", "Delete view…").into(),
                            Action::RemoveView,
                            false,
                        ));
                }
                content = content.child(manage);
                let mut actions = div().flex().flex_wrap().gap_1();
                for (i, (kind, label)) in [
                    (Some("table"), lang.text("Таблица", "Table")),
                    (Some("cards"), lang.text("Карточки", "Cards")),
                    (Some("list"), lang.text("Список", "List")),
                    (Some("kanban"), lang.text("Канбан", "Kanban")),
                    (None, lang.text("Дублировать текущее", "Duplicate current")),
                ]
                .into_iter()
                .enumerate()
                {
                    actions = actions.child(button(
                        first + 7 + i,
                        label.into(),
                        Action::EditView(ViewForm::New(kind)),
                        false,
                    ));
                }
                content = content
                    .child(
                        div()
                            .pt_2()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(lang.text("Добавить представление", "Add view")),
                    )
                    .child(actions);
            }
            if !p.view_menu {
                content = content.child(button(
                    first + 6,
                    lang.text("Ширина столбца…", "Column width…").into(),
                    Action::OpenWidth(None),
                    false,
                ));
                let mut list = div().flex().flex_wrap().gap_1();
                for (i, (key, label)) in rename::summaries::FUNCTIONS.iter().enumerate() {
                    list = list.child(button(
                        i + 3,
                        lang.text(label, key).to_owned(),
                        Action::Select(i),
                        p.current.as_deref() == Some(*key),
                    ));
                }
                content = content.child(list);
                if !p.custom.is_empty() {
                    content = content.child(
                        div()
                            .py_1()
                            .child(lang.text("Свои сводки", "Custom summaries")),
                    );
                    for (i, name) in p.custom.iter().enumerate() {
                        let index = i + rename::summaries::FUNCTIONS.len();
                        content = content.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .flex_wrap()
                                .child(button(
                                    index + 3,
                                    name.clone(),
                                    Action::Select(index),
                                    p.current.as_ref() == Some(name),
                                ))
                                .child(button(
                                    index + 3 + p.custom.len(),
                                    lang.text("Изменить…", "Edit…").into(),
                                    Action::Define(Some(i)),
                                    false,
                                ))
                                .child(button(
                                    index + 3 + 2 * p.custom.len(),
                                    lang.text("Переименовать…", "Rename…").into(),
                                    Action::Rename(i),
                                    false,
                                ))
                                .child(button(
                                    index + 3 + 3 * p.custom.len(),
                                    lang.text("Удалить…", "Delete…").into(),
                                    Action::Delete(i),
                                    false,
                                )),
                        );
                    }
                }
                footer = footer.child(button(
                    1,
                    lang.text("Добавить сводку…", "Add summary…").into(),
                    Action::Define(None),
                    false,
                ));
                if p.current.is_some() {
                    footer = footer.child(button(
                        2,
                        lang.text("Убрать сводку", "Remove summary").into(),
                        Action::Remove,
                        false,
                    ));
                }
            }
        }
        let generation = p.generation.clone();
        let stage = Arc::downgrade(&p.stage);
        let query = p
            .layout
            .as_ref()
            .filter(|_| p.review.is_none())
            .map(|l| l.query.clone());
        let title_input = p
            .layout
            .as_ref()
            .and_then(|l| l.titles.active.as_ref())
            .map(|a| a.input.clone());
        let filter_input = if p.review.is_none() {
            p.filters
                .as_ref()
                .map(|f| f.input.clone())
                .or_else(|| p.width.as_ref().map(|d| d.input.clone()))
                .or_else(|| p.view_draft.as_ref().map(|d| d.input.clone()))
        } else {
            None
        };
        let styling = p.layout.as_ref().is_some_and(|l| l.style.is_some());
        let grouping = p.layout.as_ref().is_some_and(|l| l.grouping.is_some());
        let group_fields = p.layout.as_ref().and_then(|l| {
            l.grouping
                .as_ref()
                .map(|g| Vec::from(g.inputs()))
                .or_else(|| l.style.as_ref().map(|s| Vec::from(s.inputs())))
        });
        let rename = p.draft.as_ref().is_some_and(|d| d.rename);
        let inputs = p
            .draft
            .as_ref()
            .filter(|_| p.review.is_none())
            .map(|d| (d.name.clone(), d.expression.clone()));
        div()
            .flex()
            .flex_col()
            .size_full()
            .p_2()
            .gap_2()
            .text_sm()
            .track_focus(&p.focus)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                "{} · {}{}",
                if let Some(d) = &p.view_draft {
                    match d.form {
                        ViewForm::New(_) => lang.text("Добавить представление", "Add view"),
                        ViewForm::Rename => lang.text("Переименовать", "Rename"),
                        ViewForm::Move => lang.text("Переместить", "Move"),
                    }
                } else if p.width.is_some() {
                    lang.text("Ширина столбца", "Column width")
                } else if p.filters.is_some() {
                    lang.text("Фильтры", "Filters")
                } else if let Some(layout) = &p.layout {
                    if styling {
                        lang.text("Оформление", "Appearance")
                    } else if grouping {
                        lang.text("Группировка и лимит", "Grouping and limit")
                    } else if layout.dirs.is_some() {
                        lang.text("Сортировка", "Sort")
                    } else {
                        lang.text("Столбцы", "Columns")
                    }
                } else if p.formulas.is_some() {
                    lang.text("Формулы", "Formulas")
                } else if p.view_menu {
                    lang.text("Настройки представления", "View settings")
                } else {
                    lang.text("Сводка", "Summarize")
                },
                p.title,
                if p.view_menu {
                    String::new()
                } else {
                    format!(" ({})", p.key)
                }
            )))
            .child(content)
            .when_some(p.error.clone(), |d, message| d.child(message))
            .child(footer)
            .capture_key_down(cx.listener(move |desk, e: &KeyDownEvent, w, cx| {
                if let Some(field) = &filter_input {
                    if field.read(cx).is_composing() {
                        return;
                    }
                    if e.keystroke.key == "enter" {
                        cx.stop_propagation();
                        w.prevent_default();
                        if !e.is_held {
                            desk.summary_action(
                                at,
                                &generation,
                                &stage,
                                Action::ReviewLayout,
                                w,
                                cx,
                            );
                        }
                        return;
                    }
                }
                if let Some(input) = &title_input {
                    if input.read(cx).is_composing() {
                        return;
                    }
                    if matches!(e.keystroke.key.as_str(), "enter" | "escape") {
                        cx.stop_propagation();
                        w.prevent_default();
                        if !e.is_held {
                            let action = if e.keystroke.key == "enter" {
                                Action::Change(ColumnAction::ApplyTitle)
                            } else {
                                Action::Back
                            };
                            desk.summary_action(at, &generation, &stage, action, w, cx);
                        }
                        return;
                    }
                }
                if let Some(field) = &query {
                    if field.read(cx).is_composing()
                        || group_fields
                            .as_ref()
                            .is_some_and(|fields| fields.iter().any(|f| f.read(cx).is_composing()))
                    {
                        return;
                    }
                    if e.keystroke.key == "enter" {
                        cx.stop_propagation();
                        w.prevent_default();
                        if !e.is_held {
                            let action = if styling
                                || grouping
                                || field.read(cx).value().trim().is_empty()
                            {
                                Action::ReviewLayout
                            } else {
                                Action::Change(ColumnAction::Add(None))
                            };
                            desk.summary_action(at, &generation, &stage, action, w, cx);
                        }
                        return;
                    }
                }
                if let Some((name, expression)) = &inputs {
                    if name.read(cx).is_composing() || expression.read(cx).is_composing() {
                        return;
                    }
                    if e.keystroke.key == "enter" {
                        cx.stop_propagation();
                        w.prevent_default();
                        if !e.is_held {
                            if !rename && name.read(cx).focus_handle(cx).is_focused(w) {
                                expression.update(cx, |field, cx| field.focus(w, cx));
                            } else {
                                desk.summary_action(
                                    at,
                                    &generation,
                                    &stage,
                                    Action::Preview,
                                    w,
                                    cx,
                                );
                            }
                        }
                        return;
                    }
                }
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    w.prevent_default();
                    if !e.is_held {
                        desk.summary_action(at, &generation, &stage, Action::Back, w, cx)
                    }
                }
            }))
    }
}
