use super::*;
use vault::bases::RenamePlan;

pub(super) mod appearance;
mod chooser;
mod columns;
pub(super) mod filters;
mod formulas;
pub(super) mod grouping;
mod history;
mod preview;
pub(super) mod reorder;
mod rows;
mod search_agent;
pub(super) mod summaries;
pub(super) mod titles;
pub(super) mod width;
#[derive(Clone, Copy, PartialEq)]
enum Adding {
    Empty(&'static str),
    Duplicate,
}

pub(super) fn duplicate_title(
    views: &[String],
    index: usize,
    lang: vault::UiLanguage,
) -> Option<String> {
    let source = views.get(index)?.trim();
    let used: std::collections::BTreeSet<_> =
        views.iter().map(|s| s.trim().to_lowercase()).collect();
    for n in 1..=views.len() + 1 {
        let suffix = if n == 1 {
            lang.text(" (копия)", " (copy)").to_owned()
        } else {
            format!(" ({} {n})", lang.text("копия", "copy"))
        };
        let prefix: String = source.chars().take(128 - suffix.chars().count()).collect();
        let name = format!("{}{suffix}", prefix.trim_end());
        if !used.contains(&name.trim().to_lowercase()) {
            return Some(name);
        }
    }
    None
}

pub(super) struct Edit {
    history: Option<history::Panel>,
    search: bool,
    view_filter: Option<SharedString>,
    moving: Option<usize>,
    rows: Option<rows::Found>,
    inline_focus: Option<(FocusHandle, Option<FocusHandle>)>,
    inline_at: Option<(Host, usize)>,
    columns: Option<vault::bases::Columns>,
    titles: Option<titles::Editor>,
    descending: Option<std::collections::BTreeSet<String>>,
    filters: Option<filters::Editor>,
    formula: Option<formulas::Editor>,
    grouping: Option<grouping::Editor>,
    appearance: Option<appearance::Editor>,
    width: Option<usize>,
    summaries: Option<summaries::Editor>,
    preview: Option<preview::Preview>,
    choice: usize,
    scroll: ScrollHandle,
    _watch: Option<Subscription>,
    adding: Option<Adding>,
    pub(super) input: Entity<InputState>,
    plan: Option<RenamePlan>,
    stage: Arc<()>,
    submitted: Option<SharedString>,
    scan: Arc<()>,
    links: Option<vault::Result<vault::bases::ViewLinks>>,
    move_links: Option<vault::Result<String>>,
    loading: bool,
    pub(super) reviewed: bool,
    error: Option<String>,
}
impl Edit {
    fn move_ready(&self) -> bool {
        self.moving.is_none() || matches!(&self.move_links, Some(Ok(_)))
    }

    fn removing(&self) -> bool {
        self.plan
            .as_ref()
            .is_some_and(|p| p.removed_view().is_some())
    }
    fn signature(&self, cx: &App) -> SharedString {
        let text = self.input.read(cx).value();
        if let (Some(t), Some(cols)) = (&self.titles, &self.columns) {
            return t.signature(cols, &text, cx);
        }
        if let Some(f) = &self.formula {
            return f.signature(&text, cx);
        }
        if let Some(s) = &self.summaries {
            return s.signature(cx);
        }
        if let Some(a) = &self.appearance {
            return a.signature(&text, cx);
        }
        if let Some(g) = &self.grouping {
            g.signature(&text, cx)
        } else {
            text
        }
    }
    fn composing(&self, cx: &App) -> bool {
        self.input.read(cx).is_composing()
            || self.summaries.as_ref().is_some_and(|s| s.composing(cx))
            || self.titles.as_ref().is_some_and(|t| t.composing(cx))
            || self.formula.as_ref().is_some_and(|f| {
                f.expression.read(cx).is_composing() || f.filter.read(cx).is_composing()
            })
            || self.appearance.as_ref().is_some_and(|a| a.composing(cx))
            || self.grouping.as_ref().is_some_and(|g| g.composing(cx))
    }
    fn needs_preview(&self) -> bool {
        self.formula.is_some()
            || self.filters.is_some()
            || self.descending.is_some()
            || self.grouping.is_some()
            || self.appearance.is_some()
            || self.summaries.is_some()
    }
}
#[derive(Clone, Copy)]
pub(super) enum Step {
    Search,
    Columns,
    Sort,
    Grouping,
    Formula,
    Appearance,
    Width(usize, Option<u16>),
    Summaries,
    Filters,
    Rows,
    Add,
    Duplicate,
    Move(usize, usize),
    Type(&'static str),
    Start,
    Remove,
    Preview,
    Review,
    Save,
    Cancel,
    Back,
    Previous,
    History,
}

#[cfg(all(test, windows))]
impl View {
    pub(crate) fn rename_input(&self) -> Option<&Entity<InputState>> {
        self.edit.as_ref().map(|e| &e.input)
    }
    pub(crate) fn link_count(&self) -> Option<usize> {
        Some(self.edit.as_ref()?.links.as_ref()?.as_ref().unwrap().count)
    }
    pub(crate) fn rename_conflict(&self) -> bool {
        self.edit
            .as_ref()
            .and_then(|e| e.error.as_ref())
            .is_some_and(|e| e.contains("Конфликт"))
    }
}

impl View {
    pub(super) fn has_definition_draft(&self) -> bool {
        self.summary.as_ref().is_some_and(|panel| panel.has_draft())
    }

    pub(crate) fn unfinished_input(&self) -> bool {
        self.cell.is_some()
            || self.edit.is_some()
            || self.editing_cursor()
            || self.item_review.is_some()
            || self.paste.is_some()
            || self.has_definition_draft()
    }
}

impl Desk {
    pub(crate) fn pending_base_path(&self) -> Option<&str> {
        let v = self.base.as_ref()?;
        v.unfinished_input().then_some(v.path.as_str())
    }

    pub(crate) fn main_base_edit(&self) -> bool {
        self.embeds.bases.unfinished_input()
            || self
                .split
                .iter()
                .chain(self.grid.branches.iter().map(|(_, p)| p))
                .any(|p| p.embeds.bases.unfinished_input())
    }

    pub(crate) fn guard_group_bases(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.main_base_edit() {
            return true;
        }
        self.status = self
            .appearance
            .language
            .text(
                "Завершите или отмените правку встроенной базы перед изменением групп",
                "Finish or cancel the embedded Base edit before changing groups",
            )
            .into();
        cx.notify();
        false
    }

    pub(crate) fn guard_pane_base(&mut self, pane: PaneTarget, cx: &mut Context<Self>) -> bool {
        let pending = if pane == PaneTarget::Active {
            self.embeds.bases.unfinished_input()
        } else {
            pane.pane(self)
                .is_some_and(|p| p.embeds.bases.unfinished_input())
        };
        if pending {
            self.status = self
                .appearance
                .language
                .text(
                    "Завершите или отмените правку встроенной базы перед переходом",
                    "Finish or cancel the embedded Base edit before navigating",
                )
                .into();
            cx.notify();
        }
        !pending
    }

    pub(crate) fn window_base_edit(&self, h: AnyWindowHandle, id: EntityId) -> bool {
        self.window_blocks
            .get(&id)
            .is_some_and(|v| v.window == h && v.blocks.unfinished_input())
    }

    pub(crate) fn linked_base_edit(&self, h: AnyWindowHandle, slot: usize) -> bool {
        self.linked_tab(h, slot)
            .and_then(|l| l.editor())
            .is_some_and(|e| self.window_base_edit(h, e.entity_id()))
    }

    pub(crate) fn guard_base_blocks(
        &mut self,
        window: Option<AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) -> bool {
        let pending = self
            .window_blocks
            .values()
            .find(|block| {
                window.is_none_or(|h| h == block.window) && block.blocks.unfinished_input()
            })
            .map(|block| block.window);
        let main = window.is_none() && self.main_base_edit();
        if !main && pending.is_none() {
            return true;
        }
        if window.is_none()
            && let Some(h) = pending
        {
            cx.defer(move |cx| {
                let _ = h.update(cx, |_, win, _| win.activate_window());
            });
        }
        self.status = self
            .appearance
            .language
            .text(
                "Завершите или отмените правку встроенной базы перед закрытием",
                "Finish or cancel the embedded Base edit before closing",
            )
            .into();
        cx.notify();
        false
    }

    pub(crate) fn guard_base_edit(&mut self, cx: &mut Context<Self>) -> bool {
        let lang = self.appearance.language;
        if let Some(v) = &mut self.base {
            if v.has_definition_draft() {
                self.status = lang
                    .text(
                        "Завершите или отмените настройку представления базы",
                        "Finish or cancel the Base view changes",
                    )
                    .into();
                cx.notify();
                return false;
            }
            if v.item_review.is_some() || v.paste.is_some() || v.editing_cursor() {
                self.status = lang
                    .text(
                        "Завершите или отмените правку диапазона в базе",
                        "Finish or cancel the Base range edit",
                    )
                    .into();
                cx.notify();
                return false;
            }
            v.cell_load = None;
        }
        if let Some(cell) = self.base.as_mut().and_then(|v| v.cell.as_mut()) {
            cell.error = Some(
                lang.text(
                    "Сохраните правку ячейки или нажмите Esc",
                    "Save the cell edit or press Esc",
                )
                .into(),
            );
            cx.notify();
            return false;
        }
        let Some(edit) = self.base.as_mut().and_then(|v| v.edit.as_mut()) else {
            return true;
        };
        edit.error.get_or_insert_with(|| {
            lang.text(
                "Завершите работу с представлением или закройте окно клавишей Esc.",
                "Finish editing the view or press Esc to close the dialog.",
            )
            .into()
        });
        cx.notify();
        false
    }

    pub(super) fn refresh_renamed_base(
        &mut self,
        path: &str,
        plan: &RenamePlan,
        added: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let revision = self.v.base_source_revision(path, plan.preview());
        let migrate = |state: &mut vault::BaseState| {
            if plan.migrate_position(state) && state.view_name.is_none() {
                state.view_revision = Some(revision.clone());
            }
        };
        self.bases = self.base_states();
        for entry in &mut self.closed {
            if let crate::reopen::Closed::File(view, _) = entry
                && let vault::FileView::Base(state) = view.as_mut()
            {
                migrate(state);
            }
        }
        for state in &mut self.bases {
            migrate(state);
            if state.path == path
                && let Some(index) = added
            {
                state.view = index;
                state.view_name = None;
                state.view_revision = Some(revision.clone());
                state.position = None;
            }
        }
        if let Some(state) = self.bases.iter().find(|state| state.path == path) {
            self.base = Some(self.load_base(state, cx));
        }
        // Replace the generation even for panes whose previous read is still
        // running. No callback from the old revision can populate the new view.
        for pane in self
            .split
            .iter_mut()
            .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
        {
            if let Some(pane_file::Preview::Base(view)) = &mut pane.file
                && view.path == path
            {
                let mut state = match pane.state.shared_view(path) {
                    Some(vault::FileView::Base(state)) => state.clone(),
                    _ => vault::BaseState {
                        display: None,
                        view_revision: None,
                        view_name: None,
                        path: path.to_owned(),
                        view: view.index,
                        active: true,
                        position: None,
                    },
                };
                view.capture(&mut state);
                migrate(&mut state);
                let mut next = Self::load_base_from(self.v.clone(), &state, cx);
                next.source = view.source;
                **view = next;
            }
            for file in &mut pane.state.shared {
                if let vault::FileView::Base(state) = file {
                    migrate(state)
                }
            }
        }
    }

    pub(super) fn rename_step(&mut self, step: Step, w: &mut Window, cx: &mut Context<Self>) {
        let lang = self.appearance.language;
        if self.review.is_some() || self.move_progress.is_some() || !self.workspace.bases {
            return;
        }
        let Some(view) = self.base.as_mut() else {
            return;
        };
        if view.cell.is_some() || view.empty.is_some() {
            return;
        }
        let Some(Ok(doc)) = &view.data else { return };
        if doc.table.is_err()
            && !matches!(step, Step::Search | Step::Cancel | Step::History)
            && !view.edit.as_ref().is_some_and(|e| e.history.is_some())
        {
            return;
        }
        if view.edit.as_ref().is_some_and(|e| e.composing(cx)) {
            return;
        }
        match step {
            Step::Start
            | Step::History
            | Step::Remove
            | Step::Search
            | Step::Add
            | Step::Duplicate
            | Step::Move(..)
            | Step::Columns
            | Step::Sort
            | Step::Formula
            | Step::Grouping
            | Step::Appearance
            | Step::Width(..)
            | Step::Summaries
            | Step::Filters
            | Step::Rows => {
                let summaries = if matches!(step, Step::Summaries) {
                    match doc.summary_options() {
                        Ok((rules, custom)) => Some(summaries::Editor::new(rules, custom)),
                        Err(error) => {
                            self.status = error;
                            cx.notify();
                            return;
                        }
                    }
                } else {
                    None
                };
                let appearance = if matches!(step, Step::Appearance) {
                    match doc
                        .appearance()
                        .and_then(|a| appearance::Editor::new(a, w, cx))
                    {
                        Ok(a) => Some(a),
                        Err(error) => {
                            self.status = error;
                            cx.notify();
                            return;
                        }
                    }
                } else {
                    None
                };
                let formula = if matches!(step, Step::Formula) {
                    match doc.formula_catalog() {
                        Ok(saved) => Some(formulas::Editor::new(saved, doc.views.clone(), w, cx)),
                        Err(error) => {
                            self.status = error;
                            cx.notify();
                            return;
                        }
                    }
                } else {
                    None
                };
                let grouping = if matches!(step, Step::Grouping) {
                    match doc.grouping() {
                        Ok(value) => Some(grouping::Editor::new(
                            value,
                            doc.group_choices().cloned(),
                            self.appearance.language,
                            w,
                            cx,
                        )),
                        Err(error) => {
                            self.status = error;
                            cx.notify();
                            return;
                        }
                    }
                } else {
                    None
                };
                let filters = if matches!(step, Step::Filters) {
                    match doc.filters() {
                        Ok(data) => Some(filters::Editor::new(data)),
                        Err(error) => {
                            self.status = error;
                            cx.notify();
                            return;
                        }
                    }
                } else {
                    None
                };
                let mut descending = None;
                let columns = if matches!(step, Step::Sort) {
                    match doc.sorting() {
                        Ok((cols, dirs)) => {
                            descending = Some(dirs);
                            Some(cols)
                        }
                        Err(error) => {
                            self.status = error;
                            cx.notify();
                            return;
                        }
                    }
                } else if matches!(
                    step,
                    Step::Columns
                        | Step::Formula
                        | Step::Grouping
                        | Step::Appearance
                        | Step::Summaries
                        | Step::Width(..)
                ) {
                    match doc.columns() {
                        Ok(data) => Some(data),
                        Err(error) => {
                            self.status = error;
                            cx.notify();
                            return;
                        }
                    }
                } else {
                    None
                };
                let rows = matches!(step, Step::Rows).then(|| rows::Found::new(doc, ""));
                let search = matches!(step, Step::Search | Step::Rows);
                let adding = match step {
                    Step::Add => Some(Adding::Empty("table")),
                    Step::Duplicate => Some(Adding::Duplicate),
                    _ => None,
                };
                if view
                    .edit
                    .as_ref()
                    .is_some_and(|e| !e.search || adding.is_none())
                    || view.external.is_some()
                {
                    return;
                }
                let removal = if matches!(step, Step::Remove) {
                    match self.v.plan_base_remove_view(&view.path, doc) {
                        Ok(plan) => Some(plan),
                        Err(error) => {
                            self.status = error;
                            cx.notify();
                            return;
                        }
                    }
                } else {
                    None
                };
                let moving = if let Step::Move(from, to) = step {
                    if from >= doc.views.len() || to >= doc.views.len() {
                        return;
                    }
                    Some(from)
                } else {
                    None
                };
                let width = if let Step::Width(column, _) = step {
                    Some(column)
                } else {
                    None
                };
                let name = if matches!(step, Step::History) {
                    String::new()
                } else if let Step::Move(_, to) = step {
                    (to + 1).to_string()
                } else if let Step::Width(column, pixels) = step {
                    let Some(current) = doc.table.as_ref().ok().and_then(|t| t.widths.get(column))
                    else {
                        return;
                    };
                    pixels.unwrap_or(current.round() as u16).to_string()
                } else if let Some(a) = &appearance {
                    a.text.clone()
                } else if let Some(g) = &grouping {
                    g.property.clone()
                } else if search || columns.is_some() || filters.is_some() {
                    String::new()
                } else if adding == Some(Adding::Duplicate) {
                    let Some(name) = duplicate_title(&doc.views, view.index, lang) else {
                        return;
                    };
                    name
                } else if adding.is_some() {
                    view.edit
                        .as_ref()
                        .map(|e| e.input.read(cx).value().to_string())
                        .unwrap_or_default()
                } else {
                    let Some(name) = doc.views.get(view.index) else {
                        return;
                    };
                    name.clone()
                };
                let input = cx.new(|cx| {
                    InputState::new(w, cx)
                        .default_value(name.clone())
                        .placeholder(if matches!(step, Step::History) {
                            lang.text(
                                "Поиск по дате, времени или ревизии",
                                "Search by date, time or revision",
                            )
                        } else if formula.is_some() {
                            lang.text(
                                "Имя новой формулы без formula.",
                                "New formula name without the formula. prefix",
                            )
                        } else if moving.is_some() {
                            lang.text("Новый номер представления", "New view position")
                        } else if width.is_some() {
                            lang.text(
                                "48–4096 пикселей или пусто для сброса",
                                "48–4096 pixels, or leave blank to reset",
                            )
                        } else if summaries.is_some() {
                            lang.text(
                                "Найти столбец по ключу или заголовку",
                                "Find a column by key or title",
                            )
                        } else if let Some(a) = &appearance {
                            if a.cards() {
                                lang.text(
                                    "Ключ свойства обложки, например cover",
                                    "Cover property key, e.g. cover",
                                )
                            } else {
                                lang.text(
                                    "Разделитель между свойствами",
                                    "Separator between properties",
                                )
                            }
                        } else if grouping.is_some() {
                            lang.text(
                                "Ключ группировки, например file.folder",
                                "Group by a key, e.g. file.folder",
                            )
                        } else if filters.is_some() {
                            lang.text(
                                "Например, file.ext == \"md\"",
                                "For example, file.ext == \"md\"",
                            )
                        } else if columns.is_some() {
                            lang.text(
                                "Найти свойство или ввести ключ, например status",
                                "Find a property or enter a key, e.g. status",
                            )
                        } else if rows.is_some() {
                            lang.text(
                                "Поиск по пути, группе и значениям ячеек",
                                "Search paths, groups and cell values",
                            )
                        } else if search {
                            lang.text("Поиск представлений", "Search views")
                        } else {
                            lang.text("Название представления", "View name")
                        })
                });
                let submitted = removal.as_ref().map(|_| input.read(cx).value());
                if removal.is_some() || matches!(step, Step::History) {
                    self.view_focus.focus(w, cx)
                } else {
                    input.update(cx, |i, cx| i.focus(w, cx));
                }
                let scan = Arc::new(());
                let watch = (search
                    || moving.is_some()
                    || columns.is_some()
                    || matches!(step, Step::History))
                .then(|| {
                    cx.subscribe(
                        &input,
                        |s, field, event: &gpui_component::input::InputEvent, cx| {
                            if matches!(event, gpui_component::input::InputEvent::Change)
                                && let Some(view) = &mut s.base
                                && let Some(edit) = &mut view.edit
                                && (edit.search
                                    || edit.moving.is_some()
                                    || edit.columns.is_some()
                                    || edit.history.is_some())
                                && edit.input == field
                            {
                                if let Some(h) = &mut edit.history {
                                    if !edit.loading && edit.plan.is_none() {
                                        h.filter(&field.read(cx).value());
                                        edit.stage = Arc::new(());
                                        cx.notify();
                                    }
                                    return;
                                }
                                if edit.view_filter.is_some() {
                                    edit.view_filter = Some(field.read(cx).value());
                                }
                                if edit.rows.is_some()
                                    && let Some(Ok(doc)) = &view.data
                                    && !edit.row_query_matches(&field.read(cx).value())
                                {
                                    edit.rows =
                                        Some(rows::Found::new(doc, &field.read(cx).value()));
                                }
                                if let (Some(s), Some(cols)) = (&mut edit.summaries, &edit.columns)
                                {
                                    s.search(cols, &field.read(cx).value());
                                    edit.stage = Arc::new(());
                                }
                                edit.choice = if edit
                                    .view_filter
                                    .as_ref()
                                    .is_some_and(|q| q.trim().is_empty())
                                {
                                    view.index
                                } else {
                                    0
                                };
                                edit.scroll.scroll_to_item(edit.choice);
                                cx.notify();
                            }
                        },
                    )
                });
                if !search
                    && !matches!(step, Step::History)
                    && moving.is_none()
                    && adding.is_none()
                    && columns.is_none()
                    && filters.is_none()
                {
                    let token = Arc::downgrade(&scan);
                    let vault = self.v.clone();
                    let path = view.path.clone();
                    let title = name.clone();
                    let include_default = removal.is_some() && view.index == 0;
                    let task = cx.background_executor().spawn(async move {
                        let result =
                            vault.base_view_references(&path, &title, include_default, || {
                                token.strong_count() == 0
                            });
                        (token, result)
                    });
                    cx.spawn(async move |this, cx| {
                        let (token, result) = task.await;
                        let _ = this.update(cx, |s, cx| {
                            if let Some(edit) = s.base.as_mut().and_then(|v| v.edit.as_mut())
                                && token.ptr_eq(&Arc::downgrade(&edit.scan))
                            {
                                edit.links = Some(result);
                                cx.notify()
                            }
                        });
                    })
                    .detach();
                }
                view.cell_load = None;
                let choice = if matches!(step, Step::Search) {
                    view.index
                } else {
                    0
                };
                let scroll = ScrollHandle::default();
                if choice != 0 {
                    scroll.scroll_to_item(choice);
                }
                view.edit = Some(Edit {
                    history: matches!(step, Step::History).then(history::Panel::default),
                    search,
                    view_filter: matches!(step, Step::Search).then(|| input.read(cx).value()),
                    moving,
                    rows,
                    inline_focus: None,
                    inline_at: None,
                    columns,
                    titles: matches!(step, Step::Columns).then(titles::Editor::default),
                    descending,
                    formula,
                    grouping,
                    appearance,
                    width,
                    summaries,
                    filters,
                    preview: None,
                    adding,
                    choice,
                    scroll,
                    _watch: watch,
                    scan,
                    links: None,
                    move_links: None,
                    input,
                    plan: removal,
                    stage: Arc::new(()),
                    submitted,
                    loading: false,
                    reviewed: false,
                    error: None,
                });
                if matches!(step, Step::History) {
                    self.load_base_history(None, cx);
                }
            }
            Step::Cancel => {
                let restore = view.edit.as_ref().is_some_and(|e| e.appearance.is_some());
                view.edit = None;
                if restore {
                    view.refresh_images();
                }
                self.view_focus.focus(w, cx)
            }
            _ => {
                let Some(edit) = &mut view.edit else { return };
                if edit.history.is_some() {
                    if matches!(step, Step::Back) && !edit.loading {
                        edit.plan = None;
                        edit.submitted = None;
                        edit.reviewed = false;
                        edit.error = None;
                        edit.stage = Arc::new(());
                        cx.notify();
                        return;
                    }
                    if !matches!(step, Step::Review | Step::Save) {
                        return;
                    }
                }
                if matches!(step, Step::Review | Step::Save) && !edit.move_ready() {
                    return;
                }
                if edit.removing()
                    && (!matches!(step, Step::Review | Step::Save)
                        || !matches!(&edit.links, Some(Ok(_))))
                {
                    return;
                }
                if edit.loading {
                    return;
                }
                if matches!(step, Step::Review | Step::Save)
                    && edit.needs_preview()
                    && !edit.preview.as_ref().is_some_and(|p| p.ready(&self.v))
                {
                    return;
                }
                if matches!(step, Step::Review | Step::Save)
                    && edit.plan.is_some()
                    && edit.submitted.as_ref() != Some(&edit.signature(cx))
                {
                    edit.preview = None;
                    edit.plan = None;
                    edit.submitted = None;
                    edit.stage = Arc::new(());
                    edit.reviewed = false;
                    edit.error = Some(
                        lang.text(
                            "Ввод изменился. Повторите проверку.",
                            "Input changed. Review again.",
                        )
                        .into(),
                    );
                    if let Some(draft) = edit.summaries.as_ref().and_then(|s| s.draft.as_ref()) {
                        draft.focus(w, cx);
                    } else {
                        edit.input.update(cx, |i, cx| i.focus(w, cx));
                    }
                    cx.notify();
                    return;
                }
                match step {
                    Step::Type(kind)
                        if matches!(edit.adding, Some(Adding::Empty(_))) && edit.plan.is_none() =>
                    {
                        edit.adding = Some(Adding::Empty(kind));
                        edit.error = None;
                        edit.input.update(cx, |input, cx| input.focus(w, cx));
                    }
                    Step::Type(_) => return,
                    Step::Previous
                        if edit.moving.is_none()
                            && edit.adding.is_none()
                            && edit.columns.is_none()
                            && edit.filters.is_none()
                            && self.workspace.recovery_enabled
                            && edit.plan.is_none() =>
                    {
                        let vault = self.v.clone();
                        let path = view.path.clone();
                        let Some(request) = doc.previous_name_request() else {
                            return;
                        };
                        edit.stage = Arc::new(());
                        let id = Arc::downgrade(&edit.stage);
                        edit.submitted = Some(edit.input.read(cx).value());
                        edit.loading = true;
                        edit.error = None;
                        self.view_focus.focus(w, cx);
                        let cancel = id.clone();
                        let task = cx.background_executor().spawn(async move {
                            request.plan(&vault, &path, || cancel.strong_count() == 0)
                        });
                        cx.spawn(async move |this, cx| {
                            let result = task.await;
                            let _ = this.update(cx, |s, cx| {
                                let Some(view) = &mut s.base else { return };
                                let Some(edit) = &mut view.edit else { return };
                                if !id.ptr_eq(&Arc::downgrade(&edit.stage)) || !edit.loading {
                                    return;
                                }
                                edit.loading = false;
                                edit.stage = Arc::new(());
                                if edit.input.read(cx).is_composing()
                                    || edit.submitted.as_ref() != Some(&edit.signature(cx))
                                {
                                    edit.submitted = None;
                                    edit.error = Some(
                                        lang.text(
                                            "Введённое имя изменилось. Повторите проверку.",
                                            "The name changed. Review again.",
                                        )
                                        .into(),
                                    );
                                    cx.notify();
                                    return;
                                }
                                match result {
                                    Ok(plan) => {
                                        edit.plan = Some(plan);
                                        edit.reviewed = false;
                                    }
                                    Err(e) => edit.error = Some(e),
                                }
                                cx.notify()
                            });
                        })
                        .detach();
                    }
                    Step::Previous => return,
                    Step::Preview => {
                        let name = edit.input.read(cx).value();
                        let result = if let Some(f) = &edit.formula {
                            if f.rename.is_some() {
                                self.v.plan_base_rename_formula(
                                    &view.path,
                                    doc,
                                    f.name(&name),
                                    name.as_ref(),
                                )
                            } else if f.remove {
                                self.v
                                    .plan_base_remove_formula(&view.path, doc, f.name(&name))
                            } else {
                                self.v.plan_base_formula(
                                    &view.path,
                                    doc,
                                    f.name(&name),
                                    &f.expression.read(cx).value(),
                                    f.selected.is_none(),
                                    f.show,
                                )
                            }
                        } else if let Some(from) = edit.moving {
                            name.trim()
                                .parse::<usize>()
                                .ok()
                                .and_then(|n| n.checked_sub(1))
                                .ok_or_else(|| {
                                    format!(
                                        "{} {}",
                                        lang.text(
                                            "Укажите позицию от 1 до",
                                            "Enter a position from 1 to"
                                        ),
                                        doc.views.len()
                                    )
                                })
                                .and_then(|to| {
                                    self.v.plan_base_move_view(&view.path, doc, from, to)
                                })
                        } else if let Some(column) = edit.width {
                            let pixels = if name.trim().is_empty() {
                                Ok(None)
                            } else {
                                name.trim().parse::<u16>().map(Some).map_err(|_| {
                                    lang.text(
                                        "Введите целую ширину от 48 до 4096",
                                        "Enter a whole number from 48 to 4096",
                                    )
                                    .to_owned()
                                })
                            };
                            pixels.and_then(|n| self.v.plan_base_width(&view.path, doc, column, n))
                        } else if let Some(s) = &edit.summaries {
                            s.plan(&self.v, &view.path, doc, cx)
                        } else if let Some(a) = &edit.appearance {
                            a.settings(&name, cx).and_then(|next| {
                                self.v.plan_base_appearance(&view.path, doc, &next)
                            })
                        } else if let Some(g) = &edit.grouping {
                            g.settings(&name, cx)
                                .and_then(|next| self.v.plan_base_grouping(&view.path, doc, &next))
                        } else if let Some(filters) = &edit.filters {
                            if !name.trim().is_empty() {
                                Err(lang
                                    .text(
                                        "Примените введённое выражение или очистите поле",
                                        "Apply the expression or clear the field",
                                    )
                                    .into())
                            } else {
                                self.v.plan_base_filters(&view.path, doc, &filters.data)
                            }
                        } else if let Some(cols) = &edit.columns {
                            if let Some(dirs) = &edit.descending {
                                self.v.plan_base_sort(&view.path, doc, &cols.order, dirs)
                            } else if let Some(t) = &edit.titles {
                                if t.active.is_some() {
                                    return;
                                }
                                self.v.plan_base_columns_and_titles(
                                    &view.path,
                                    doc,
                                    &cols.order,
                                    &t.changes,
                                )
                            } else {
                                self.v.plan_base_columns(&view.path, doc, &cols.order)
                            }
                        } else if edit.adding == Some(Adding::Duplicate) {
                            self.v.plan_base_duplicate_view(&view.path, doc, &name)
                        } else if let Some(Adding::Empty(kind)) = edit.adding {
                            self.v.plan_base_add_view(&view.path, doc, &name, kind)
                        } else {
                            self.v.plan_base_rename(&view.path, doc, &name)
                        };
                        match result {
                            Ok(plan) => {
                                if edit.needs_preview() {
                                    let temporary = if edit.descending.is_some()
                                        || edit.formula.as_ref().is_some_and(|f| f.remove)
                                    {
                                        None
                                    } else {
                                        view.sort
                                    };
                                    let key = edit
                                        .formula
                                        .as_ref()
                                        .filter(|f| !f.remove && f.rename.is_none())
                                        .map(|f| format!("formula.{}", f.name(&name)));
                                    match preview::Preview::start(
                                        self.v.clone(),
                                        doc,
                                        &plan,
                                        temporary,
                                        edit.appearance.is_some(),
                                        key,
                                        edit.summaries.as_ref().and_then(|s| s.name(cx)),
                                        cx,
                                    ) {
                                        Ok(preview) => edit.preview = Some(preview),
                                        Err(message) => {
                                            edit.error = Some(message);
                                            cx.notify();
                                            return;
                                        }
                                    }
                                }
                                edit.stage = Arc::new(());
                                if edit.moving.is_some() {
                                    edit.move_links = None;
                                    if let Some(check) = plan.link_check() {
                                        let token = Arc::downgrade(&edit.stage);
                                        let cancel = token.clone();
                                        let vault = self.v.clone();
                                        let task = cx.background_executor().spawn(async move {
                                            check
                                                .scan(&vault, || cancel.strong_count() == 0)
                                                .map(|report| report.summary_in(lang))
                                        });
                                        cx.spawn(async move |this, cx| {
                                            let result = task.await;
                                            let _ = this.update(cx, |s, cx| {
                                                if let Some(edit) =
                                                    s.base.as_mut().and_then(|v| v.edit.as_mut())
                                                    && token.ptr_eq(&Arc::downgrade(&edit.stage))
                                                {
                                                    edit.move_links = Some(result);
                                                    cx.notify();
                                                }
                                            });
                                        })
                                        .detach();
                                    } else {
                                        edit.move_links = Some(Ok(lang
                                            .text(
                                                "Первое представление не изменится",
                                                "The first view will stay unchanged",
                                            )
                                            .into()));
                                    }
                                }
                                edit.plan = Some(plan);
                                edit.submitted = Some(edit.signature(cx));
                                edit.error = None;
                                edit.reviewed = false;
                                self.view_focus.focus(w, cx)
                            }
                            Err(e) => edit.error = Some(e),
                        }
                    }
                    Step::Back => {
                        edit.preview = None;
                        edit.stage = Arc::new(());
                        edit.submitted = None;
                        edit.plan = None;
                        edit.error = None;
                        edit.reviewed = false;
                        if let Some(f) = &edit.formula {
                            if f.rename.is_some() {
                                edit.input.update(cx, |i, cx| i.focus(w, cx));
                            } else if f.remove {
                                self.view_focus.focus(w, cx);
                            } else {
                                f.expression.update(cx, |i, cx| i.focus(w, cx));
                            }
                        } else if let Some(draft) =
                            edit.summaries.as_ref().and_then(|s| s.draft.as_ref())
                        {
                            draft.focus(w, cx);
                        } else {
                            edit.input.update(cx, |i, cx| i.focus(w, cx));
                        }
                        if edit.appearance.is_some() {
                            view.refresh_images();
                        }
                    }
                    Step::Review => {
                        if (edit.moving.is_some()
                            || edit.filters.is_some()
                            || edit.columns.is_some()
                            || edit.adding.is_some()
                            || edit.history.is_some()
                            || edit.links.is_some())
                            && edit.plan.is_some()
                            && view.external.is_none()
                        {
                            edit.reviewed = !edit.reviewed
                        }
                    }
                    Step::Save => {
                        let Some(plan) = &edit.plan else { return };
                        if !edit.reviewed || view.external.is_some() {
                            return;
                        }
                        if let Err(e) = self.v.apply_base_rename(plan, edit.reviewed) {
                            edit.error = Some(e);
                            edit.reviewed = false;
                        } else {
                            let path = view.path.clone();
                            let plan = edit.plan.take().unwrap();
                            let removed = plan.removed_view().is_some();
                            let moved = edit.moving.is_some();
                            let changed_filters = edit.filters.is_some();
                            let changed_width = edit.width.is_some();
                            let changed_summaries = edit.summaries.is_some();
                            let changed_appearance = edit.appearance.is_some();
                            let removed_formula = edit.formula.as_ref().is_some_and(|f| f.remove);
                            let renamed_formula =
                                edit.formula.as_ref().is_some_and(|f| f.rename.is_some());
                            let changed_formula = edit.formula.is_some();
                            let changed_group = edit.grouping.is_some();
                            let changed_sort = edit.descending.is_some();
                            let changed_order = edit.columns.is_some();
                            let duplicated = edit.adding == Some(Adding::Duplicate);
                            let added = edit.adding.map(|_| doc.views.len());
                            self.refresh_renamed_base(&path, &plan, added, cx);
                            self.view_focus.focus(w, cx);
                            self.status = if plan.restored_source().is_some() {
                                lang.text(
                                    "База восстановлена. Предыдущая версия сохранена в истории",
                                    "Base restored. Previous version saved in history",
                                )
                            } else if removed {
                                lang.text(
                                    "Представление удалено. Заметки сохранены без изменений",
                                    "View deleted. Notes unchanged",
                                )
                            } else if moved {
                                lang.text("Порядок представлений сохранён", "View order saved")
                            } else if changed_filters {
                                lang.text("Фильтры сохранены", "Filters saved")
                            } else if changed_width {
                                lang.text("Ширина столбца сохранена", "Column width saved")
                            } else if changed_summaries {
                                lang.text("Сводки таблицы сохранены", "Table summaries saved")
                            } else if changed_appearance {
                                lang.text("Оформление сохранено", "Appearance saved")
                            } else if renamed_formula {
                                lang.text(
                                    "Формула переименована. Ссылки в базе обновлены",
                                    "Formula renamed. References updated in this base",
                                )
                            } else if removed_formula {
                                lang.text(
                                    "Формула удалена из базы. Заметки не изменены",
                                    "Formula removed from this base. Notes unchanged",
                                )
                            } else if changed_formula {
                                lang.text("Формула сохранена", "Formula saved")
                            } else if changed_group {
                                lang.text(
                                    "Группировка и лимит сохранены",
                                    "Grouping and limit saved",
                                )
                            } else if changed_sort {
                                lang.text("Сортировка сохранена", "Sort order saved")
                            } else if changed_order {
                                lang.text("Настройки свойств сохранены", "Property settings saved")
                            } else if duplicated {
                                lang.text("Копия представления создана", "View duplicated")
                            } else if added.is_some() {
                                lang.text("Представление добавлено", "View added")
                            } else {
                                lang.text("Название представления сохранено", "View name saved")
                            }
                            .into();
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
        cx.notify()
    }
    pub(crate) fn base_edit_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.view_focus.is_focused(w)
            && let Some(token) = self
                .base
                .as_ref()
                .filter(|v| v.unresolved.is_some())
                .map(|v| Arc::downgrade(&v.generation))
            && self.base_alternatives_key(None, &token, e, w, cx)
        {
            return true;
        }
        if let Some(redo) = crate::hotkeys::history_redo(&e.keystroke)
            && self.view_focus.is_focused(w)
            && self
                .base
                .as_ref()
                .is_some_and(|v| !v.source && v.mcp_idle())
        {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                self.preview_history(None, redo, w, cx);
            }
            return true;
        }
        if e.keystroke.key == "escape"
            && self
                .base
                .as_mut()
                .is_some_and(|v| v.item_review.take().is_some() || v.paste.take().is_some())
        {
            cx.stop_propagation();
            w.prevent_default();
            self.view_focus.focus(w, cx);
            cx.notify();
            return true;
        }
        if e.keystroke.key == "escape" && self.base.as_mut().and_then(|v| v.resize.take()).is_some()
        {
            cx.stop_propagation();
            cx.notify();
            return true;
        }
        if self.empty_key(e, w, cx) || self.base_cell_key(e, w, cx) {
            return true;
        }
        let Some(edit) = self.base.as_ref().and_then(|v| v.edit.as_ref()) else {
            if crate::hotkeys::chord(&e.keystroke).as_deref() == Some("Ctrl+F")
                && self.view_focus.is_focused(w)
                && self.base.as_ref().is_some_and(|v| {
                    !v.source
                        && v.data
                            .as_ref()
                            .is_some_and(|d| d.as_ref().is_ok_and(|doc| doc.table.is_ok()))
                })
            {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    self.rename_step(Step::Rows, w, cx)
                }
                return true;
            }
            return false;
        };
        if edit.composing(cx) {
            return true;
        }
        if edit.formula.is_some() && edit.plan.is_none() && self.formula_completion_key(e, w, cx) {
            return true;
        }
        let Some(edit) = self.base.as_ref().and_then(|v| v.edit.as_ref()) else {
            return true;
        };
        if edit.titles.as_ref().is_some_and(|t| t.active.is_some()) {
            if matches!(e.keystroke.key.as_str(), "enter" | "escape") {
                let stage = edit.stage.clone();
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    self.finish_title(&stage, e.keystroke.key == "enter", w, cx)
                }
            }
            return true;
        }
        if edit.rows.is_some() && e.keystroke.key != "escape" {
            return self.row_search_key(edit.input.entity_id(), e, w, cx);
        }
        if edit.search && e.keystroke.key != "escape" {
            return self.base_search_key(None, edit.input.entity_id(), e, w, cx);
        }
        if edit.columns.is_some()
            && edit.formula.is_none()
            && edit.grouping.is_none()
            && edit.appearance.is_none()
            && edit.summaries.is_none()
            && edit.width.is_none()
            && edit.plan.is_none()
            && e.keystroke.key == "enter"
            && !edit.input.read(cx).value().trim().is_empty()
        {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                let id = edit.stage.clone();
                let key = edit.input.read(cx).value().trim().to_owned();
                self.change_column(&id, key, columns::Change::Add, w, cx);
            }
            return true;
        }
        let action = match e.keystroke.key.as_str() {
            "escape"
                if edit.preview.is_some() || (edit.history.is_some() && edit.plan.is_some()) =>
            {
                Step::Back
            }
            "escape" => Step::Cancel,
            "enter" if edit.plan.is_none() => Step::Preview,
            _ => return true,
        };
        cx.stop_propagation();
        w.prevent_default();
        if !e.is_held {
            self.rename_step(action, w, cx)
        }
        true
    }
    pub(super) fn rename_button(
        &self,
        v: &View,
        step: Step,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        self.base_action_button(v, step, None, cx)
    }

    pub(super) fn base_tool(&self, v: &View, step: Step, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let icon = match step {
            Step::Search => (
                Icon::TabList,
                lang.text("Выбрать представление", "Choose view"),
            ),
            Step::Add => (Icon::Add, lang.text("Добавить представление", "Add view")),
            Step::Duplicate => (
                Icon::CopyBlock,
                lang.text("Дублировать представление", "Duplicate view"),
            ),
            Step::Move(..) => (
                Icon::MoveView,
                lang.text("Переместить представление", "Move view"),
            ),
            Step::Remove => (
                Icon::DeleteView,
                lang.text("Удалить представление…", "Delete view…"),
            ),
            Step::Filters => (Icon::Filter, lang.text("Фильтры", "Filters")),
            Step::Sort => (Icon::SortFiles, lang.text("Сортировка", "Sort")),
            Step::Grouping => (
                Icon::GroupRows,
                lang.text("Группировка и лимит", "Group and limit"),
            ),
            Step::Width(..) => (
                Icon::ColumnWidth,
                lang.text("Ширина столбцов", "Column widths"),
            ),
            Step::Summaries => (Icon::Sum, lang.text("Сводки", "Summaries")),
            Step::Appearance => (Icon::Settings, lang.text("Оформление", "Appearance")),
            Step::Columns => (Icon::PropertyList, lang.text("Свойства", "Properties")),
            Step::Formula => (Icon::Formula, lang.text("Формулы", "Formulas")),
            Step::Rows => (Icon::Search, lang.text("Найти в базе", "Search in base")),
            Step::History => (Icon::Clock, lang.text("История базы", "Base history")),
            Step::Start => (
                Icon::RenameView,
                lang.text("Переименовать представление", "Rename view"),
            ),
            _ => return self.base_action_button(v, step, None, cx),
        };
        self.base_action_button(v, step, Some(icon), cx)
    }

    fn base_action_button(
        &self,
        v: &View,
        step: Step,
        tool: Option<(Icon, &'static str)>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let (id, label) = match step {
            Step::Move(..) => (145135, lang.text("Переместить", "Move")),
            Step::Rows => (145126, lang.text("Найти", "Find")),
            Step::Filters => (145127, lang.text("Фильтры", "Filters")),
            Step::Sort => (145129, lang.text("Сортировка", "Sort")),
            Step::Formula => (145138, lang.text("Формулы", "Formulas")),
            Step::Grouping => (145130, lang.text("Группы и лимит", "Group and limit")),
            Step::Appearance => (145131, lang.text("Оформление", "Appearance")),
            Step::Width(..) => (145133, lang.text("Ширина", "Width")),
            Step::Summaries => (145132, lang.text("Сводки", "Summaries")),
            Step::Columns => (145125, lang.text("Свойства", "Properties")),
            Step::Search => (145120, lang.text("Представления ▾", "Views ▾")),
            Step::Duplicate if v.edit.as_ref().is_some_and(|e| e.search) => (
                145134,
                lang.text("Дублировать открытое", "Duplicate current view"),
            ),
            Step::Duplicate => (145134, lang.text("Дублировать", "Duplicate")),
            Step::Add => (145121, lang.text("+ Добавить", "+ Add")),
            Step::Type("table") => (145122, lang.text("Таблица", "Table")),
            Step::Type("cards") => (145123, lang.text("Карточки", "Cards")),
            Step::Type("kanban") => (145149, lang.text("Канбан", "Kanban")),
            Step::Type(_) => (145124, lang.text("Список", "List")),
            Step::Remove => (145136, lang.text("Удалить представление…", "Delete view…")),
            Step::History => (145139, lang.text("История", "History")),
            Step::Start => (145010, lang.text("Переименовать", "Rename")),
            Step::Preview if v.edit.as_ref().is_some_and(|e| e.preview.is_some()) => {
                (145128, lang.text("Пересчитать строки", "Recalculate rows"))
            }
            Step::Preview => (145011, lang.text("Проверить", "Review")),
            Step::Review => (
                145012,
                if v.edit.as_ref().is_some_and(|e| e.reviewed) {
                    lang.text(
                        "☑ Исходник и поля проверены",
                        "☑ I reviewed the source and fields",
                    )
                } else {
                    lang.text(
                        "☐ Исходник и поля проверены",
                        "☐ I reviewed the source and fields",
                    )
                },
            ),
            Step::Save if v.edit.as_ref().is_some_and(Edit::removing) => {
                (145137, lang.text("Удалить представление", "Delete view"))
            }
            Step::Save if v.edit.as_ref().is_some_and(|e| e.history.is_some()) => {
                (145140, lang.text("Восстановить базу", "Restore base"))
            }
            Step::Save => (145013, lang.text("Сохранить", "Save")),
            Step::Cancel => (145014, lang.text("Отмена", "Cancel")),
            Step::Previous => (
                145016,
                lang.text("Вернуть прежнее имя", "Restore previous name"),
            ),
            Step::Back => (145015, lang.text("Назад", "Back")),
        };
        let token = Arc::downgrade(&v.generation);
        let stage = v.edit.as_ref().map(|edit| Arc::downgrade(&edit.stage));
        let tint = self.selected();
        let d = div().id(id);
        let d = match tool {
            Some((icon, title)) => self.base_icon(d, icon, title),
            None => d
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .hover(move |d| d.bg(tint))
                .child(label),
        };
        let d = d.on_click(cx.listener(move |s, _, w, cx| {
            if s.base.as_ref().is_some_and(|v| {
                token.ptr_eq(&Arc::downgrade(&v.generation))
                    && match (&stage, &v.edit) {
                        (None, None) => true,
                        (Some(id), Some(edit)) => id.ptr_eq(&Arc::downgrade(&edit.stage)),
                        _ => false,
                    }
            }) {
                s.rename_step(step, w, cx)
            }
        }));
        #[cfg(all(test, windows))]
        let d = if self
            .base
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(&active.generation, &v.generation))
        {
            smoke::toolbar_point(d, id)
        } else {
            d
        };
        d
    }
    pub(crate) fn base_rename_overlay(&self, cx: &Context<Self>) -> Option<Div> {
        let view = self.base.as_ref()?;
        if let Some(p) = &view.empty {
            return Some(self.empty_form(p, cx));
        }
        if let Some(cell) = &view.cell {
            return Some(self.base_cell_form(cell, cx));
        }
        let edit = view.edit.as_ref()?;
        let form = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(760.))
            .max_h_full()
            .when(
                edit.plan.is_some()
                    || edit.history.is_some()
                    || edit.moving.is_some()
                    || edit.search
                    || edit.columns.is_some()
                    || edit.filters.is_some(),
                |d| d.h_full(),
            )
            .rounded_lg()
            .shadow_lg()
            .border_1()
            .border_color(self.selected())
            .bg(self.panel())
            .p_4()
            .gap_2();
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000066))
                .p_4()
                .flex()
                .items_center()
                .justify_center()
                .child(self.rename_form(form, view, edit, cx)),
        )
    }
    fn rename_form(&self, mut area: Div, view: &View, edit: &Edit, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        macro_rules! message {
            ($ru:literal, $en:literal $(, $arg:expr)* $(,)?) => {
                match lang {
                    vault::UiLanguage::Ru => format!($ru $(, $arg)*),
                    vault::UiLanguage::En => format!($en $(, $arg)*),
                }
            };
        }
        if let Some(panel) = &edit.history {
            return self.base_history_form(area, view, edit, panel, cx);
        }
        if let Some(found) = &edit.rows {
            return self.row_search_form(area, view, edit, found, cx);
        }
        if edit.search {
            return self.base_search_form(area, view, edit, None, cx);
        }
        let button = |step| self.rename_button(view, step, cx);
        area = area.child(div().truncate().child(format!(
            "{} · {}",
            view.path,
            if edit.removing() {
                lang.text("Удаление представления", "Delete view")
            } else if edit.moving.is_some() {
                lang.text("Позиция представления", "View position")
            } else if edit.filters.is_some() {
                lang.text("Фильтры базы", "Base filters")
            } else if edit.width.is_some() {
                lang.text("Ширина столбца · пиксели", "Column width in pixels")
            } else if edit.summaries.is_some() {
                lang.text("Сводки таблицы", "Table summaries")
            } else if let Some(a) = &edit.appearance {
                if a.cards() {
                    lang.text("Карточки · свойство обложки", "Cards · Cover property")
                } else {
                    lang.text("Список · разделитель свойств", "List · Property separator")
                }
            } else if edit.formula.is_some() {
                lang.text("Вычисляемые свойства", "Computed properties")
            } else if edit.grouping.is_some() {
                lang.text(
                    "Группы и лимит · свойство группировки",
                    "Group and limit · Group by",
                )
            } else if edit.descending.is_some() {
                lang.text("Сортировка представления", "Sort view")
            } else if edit.columns.is_some() {
                lang.text("Свойства представления", "View properties")
            } else if edit.adding == Some(Adding::Duplicate) {
                lang.text("Дублирование представления", "Duplicate view")
            } else if edit.adding.is_some() {
                lang.text("Добавление представления", "Add view")
            } else {
                lang.text("Переименование представления", "Rename view")
            }
        )));
        if let Some(message) = &view.external {
            let input = edit.input.clone();
            let group = (edit.titles.is_some()
                || edit.formula.is_some()
                || edit.grouping.is_some()
                || edit.appearance.is_some()
                || edit.summaries.is_some())
            .then(|| edit.signature(cx));
            let sorting=edit.descending.as_ref().zip(edit.columns.as_ref()).map(|(dirs,cols)|cols.order.iter().map(|key|serde_json::json!({"property":key,"direction":if dirs.contains(key){"DESC"}else{"ASC"}})).collect::<Vec<_>>());
            let filters = edit
                .filters
                .as_ref()
                .map(|f| serde_json::json!({"common":f.data.common,"local":f.data.local}));
            area = area
                .child(div().text_color(self.accent()).child(message.clone()))
                .child(
                    div()
                        .id("copy-base-draft")
                        .cursor_pointer()
                        .child(if group.is_some() {
                            lang.text("Скопировать настройки", "Copy settings")
                        } else if filters.is_some() {
                            lang.text(
                                "Скопировать оба фильтра и ввод",
                                "Copy both filters and input",
                            )
                        } else if sorting.is_some() {
                            lang.text("Скопировать сортировку и ввод", "Copy sort order and input")
                        } else {
                            lang.text("Скопировать ввод", "Copy input")
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if !input.read(cx).is_composing() {
                                let text = input.read(cx).value().to_string();
                                let text = if let Some(g) = &group {
                                    g.to_string()
                                } else if let Some(filters) = &filters {
                                    serde_json::json!({"filters":filters,"input":text}).to_string()
                                } else if let Some(sort) = &sorting {
                                    serde_json::json!({"sort":sort,"input":text}).to_string()
                                } else {
                                    text
                                };
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                                s.status = lang.text("Ввод скопирован", "Input copied").into();
                                cx.notify()
                            }
                        })),
                );
        }
        if let Some(error) = &edit.error {
            area = area.child(div().text_color(self.accent()).child(error.clone()))
        }
        let mut actions = div().flex().flex_wrap().gap_1().child(button(Step::Cancel));
        if let Some(plan) = &edit.plan {
            if edit.removing() {
                area=area.child(div().font_weight(FontWeight::SEMIBOLD).child(message!("Удалить «{}»? Затем откроется «{}».", "Delete “{}”? “{}” will open next.",plan.before(),plan.after())))
                    .child(lang.text("Заметки и ссылки останутся без изменений. Ссылки на удалённый вид могут перестать работать.", "Notes and links will stay unchanged. Links to the deleted view may stop working."));
                if view.index == 0 {
                    area = area.child(lang.text(
                        "Ссылки без имени представления могут открыть другое представление.",
                        "Links without a view name may open a different view.",
                    ));
                }
            } else if edit.moving.is_some() {
                area=area.child(format!("{} → {}",plan.before(),plan.after()))
                    .child(lang.text("Проверьте порядок и поля YAML. При смене первого представления ссылки без имени могут открывать другой вид.", "Review the order and YAML fields. Changing the first view may redirect links without a view name."));
            } else if edit.filters.is_some() {
                area=area.child(lang.text("Проверьте оба фильтра и дополнительные поля YAML. Заметки останутся без изменений.", "Review both filters and the extra YAML fields. Notes will stay unchanged."));
            } else if edit.width.is_some() {
                area = area.child(lang.text(
                    "Проверьте ширину и остальные поля YAML текущей таблицы.",
                    "Review the column width and other YAML fields for this table.",
                ));
            } else if let Some(s) = &edit.summaries {
                area=area.child(if s.draft.is_some(){
                    lang.text("Формула общая для всей базы. Пересчитываются все затронутые представления. Ниже показаны итоги текущей таблицы и список представлений.", "This formula applies to the whole base. All affected views will be recalculated. The current table totals and list of views appear below.")
                }else{lang.text("Проверьте итоги и дополнительные поля YAML. Изменения затронут только сводки текущей таблицы.", "Review the totals and extra YAML fields. Only the summaries for this table will change.")});
            } else if edit.appearance.is_some() {
                area = area.child(lang.text(
                    "Проверьте образец, настройки оформления и дополнительные поля YAML.",
                    "Review the sample, appearance settings and extra YAML fields.",
                ));
            } else if edit.formula.as_ref().is_some_and(|f| f.rename.is_some()) {
                area=area.child(lang.text("Проверьте имя и ссылки в YAML. Пересчитываются перечисленные представления. Внешние файлы и неизвестные поля не изменятся.", "Review the name and references in the YAML. The listed views will be recalculated. External files and unknown fields will stay unchanged."));
            } else if edit.formula.is_some() {
                area=area.child(lang.text("Проверьте результаты и поля YAML. Формула изменится во всей базе. Ниже показано только текущее представление.", "Review the results and YAML fields. The formula will change across the base. Only the current view appears below."));
            } else if edit.grouping.is_some() {
                area=area.child(lang.text("Проверьте состав групп, лимит и дополнительные поля YAML. Лимит может обрезать последнюю группу.", "Review the groups, limit and extra YAML fields. The limit may cut off the last group."));
            } else if edit.descending.is_some() {
                area=area.child(lang.text("Проверьте порядок строк и дополнительные поля YAML. После сохранения временная сортировка сбросится.", "Review the row order and extra YAML fields. Saving will reset temporary sorting."));
            } else if edit.columns.is_some() {
                area = area.child(lang.text("Подписи общие для всей базы. Порядок свойств относится к текущему представлению. Проверьте изменения и дополнительные поля YAML.", "Labels apply to the whole base. Property order applies to this view. Review the changes and extra YAML fields."));
            } else if edit.adding == Some(Adding::Duplicate) {
                area = area.child(message!("Копия «{}» появится в конце списка. Проверьте настройки и дополнительные поля YAML.", "The copy “{}” will appear at the end of the list. Review its settings and extra YAML fields.",plan.after()));
            } else if edit.adding.is_some() {
                area = area.child(message!(
                    "Новое представление «{}» · проверьте YAML и дополнительные поля",
                    "New view “{}” · Review the YAML and extra fields",
                    plan.after()
                ));
            } else {
                area=area.child(div().font_weight(FontWeight::SEMIBOLD).child(format!("«{}» → «{}»",plan.before(),plan.after())))
                .child(lang.text("Проверьте YAML перед записью. Изменится только название. Ссылки на старое имя останутся прежними.", "Review the YAML before saving. Only the name will change. Links to the old name will stay unchanged."));
            }
            let mut source = div()
                .id("base-review")
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .p_3()
                .bg(self.panel())
                .map(crate::fonts::code_style)
                .whitespace_nowrap();
            if let Some(preview) = &edit.preview {
                source = source.child(self.filter_report(preview, cx));
            }
            if edit.needs_preview() || edit.width.is_some() || edit.titles.is_some() {
                source = source.child(
                    div()
                        .child(message!(
                            "Было\n{}\nСтанет\n{}\n",
                            "Before\n{}\nAfter\n{}\n",
                            plan.before(),
                            plan.after()
                        ))
                        .pb_2(),
                );
            }
            if edit.moving.is_some() {
                let report = match &edit.move_links {
                    None => lang
                        .text(
                            "Ищем ссылки без имени представления…",
                            "Finding links without a view name…",
                        )
                        .to_owned(),
                    Some(Err(e)) => message!(
                        "Не удалось проверить ссылки · {e}",
                        "Could not check links · {e}"
                    ),
                    Some(Ok(text)) => text.clone(),
                };
                source = source.child(div().child(report).pb_2());
            } else if edit.adding.is_none() && edit.columns.is_none() && edit.filters.is_none() {
                let Some(result) = &edit.links else {
                    return area
                        .child(lang.text(
                            "Ищем ссылки в заметках и на холстах…",
                            "Finding links in notes and canvases…",
                        ))
                        .child(actions);
                };
                let report = match result {
                    Err(e) => message!(
                        "Не удалось проверить ссылки · {e}",
                        "Could not check links · {e}"
                    ),
                    Ok(links) => {
                        let mut text = message!(
                            "Сохранённые файлы · ссылок на прежнее имя {} · неоднозначных {} · файлов пропущено {}",
                            "Saved files · Links to the previous name {} · Ambiguous {} · Files skipped {}",
                            links.count,
                            links.ambiguous,
                            links.skipped
                        );
                        if edit.removing() {
                            text = message!(
                                "Сохранённые файлы · ссылок по имени {} · неоднозначных {} · файлов пропущено {}",
                                "Saved files · Named links {} · Ambiguous {} · Files skipped {}",
                                links.count,
                                links.ambiguous,
                                links.skipped
                            );
                            if view.index == 0 {
                                text.push_str(&message!(
                                    " · без имени {}",
                                    " · Unnamed {}",
                                    links.unqualified
                                ));
                            }
                        }
                        if links.skipped > 0 {
                            text.push_str(lang.text(
                                "\nПроверка неполная. В пропущенных файлах могут остаться ссылки.",
                                "\nScan incomplete. Skipped files may contain links.",
                            ));
                        }
                        for location in links.display_locations_in(lang) {
                            text.push('\n');
                            text.push_str(&location)
                        }
                        if links.count + links.ambiguous + links.unqualified > links.locations.len()
                        {
                            text.push_str(&message!(
                                "\nПоказано адресов {}",
                                "\nLocations shown {}",
                                links.locations.len()
                            ))
                        }
                        text
                    }
                };
                source = source.child(div().child(report).pb_2());
            }
            if !plan.fields().is_empty() {
                source = source.child(div().text_color(self.accent()).child(message!(
                    "Дополнительные поля · {}\n",
                    "Extra fields · {}\n",
                    plan.fields().join(", ")
                )));
            }
            if let Some(removed) = plan.removed_view() {
                source = source
                    .child(
                        div()
                            .child(lang.text("Удаляемый фрагмент YAML", "YAML to remove"))
                            .text_color(self.accent()),
                    )
                    .child(div().child(removed.to_owned()).pb_2())
                    .child(
                        div()
                            .child(lang.text("После удаления", "After deletion"))
                            .text_color(self.accent()),
                    );
            }
            area = area.child(source.child(plan.preview().to_owned()));
            let ready = edit.move_ready()
                && (!edit.removing() || matches!(&edit.links, Some(Ok(_))))
                && (!edit.needs_preview()
                    || edit.preview.as_ref().is_some_and(|p| p.ready(&self.v)));
            if ready && view.external.is_none() {
                area = area.child(button(Step::Review));
            }
            if !edit.removing() {
                actions = actions.child(button(Step::Back));
            }
            if view.external.is_none()
                && edit
                    .preview
                    .as_ref()
                    .is_some_and(preview::Preview::finished)
            {
                actions = actions.child(button(Step::Preview));
            }
            if ready && edit.reviewed && view.external.is_none() {
                actions = actions.child(button(Step::Save))
            }
        } else {
            if edit.loading {
                return area
                    .child(lang.text("Поиск в локальной истории…", "Searching local history…"))
                    .child(actions);
            }
            if let Some(active) = edit.titles.as_ref().and_then(|t| t.active.as_ref()) {
                return area.child(self.title_form(edit, active, cx));
            }
            if let (Some(f), Some(cols)) = (&edit.formula, &edit.columns) {
                return area
                    .child(self.formula_form(edit, f, cols, cx))
                    .child(actions.child(button(Step::Preview)));
            }
            if let Some(draft) = edit.summaries.as_ref().and_then(|s| s.draft.as_ref()) {
                return area
                    .child(self.summary_draft(edit, draft, cx))
                    .child(actions.child(button(Step::Preview)));
            }
            area = area.child(Input::new(&edit.input));
            if let Some(from) = edit.moving {
                area = area.child(self.move_view_form(view, edit, from, cx));
            } else if let Some(filters) = &edit.filters {
                area = area.child(self.filters_form(edit, filters, cx));
            } else if let Some(column) = edit.width {
                area = area.child(self.width_form(view, edit, column, cx));
            } else if let (Some(s), Some(cols)) = (&edit.summaries, &edit.columns) {
                area = area.child(self.summaries_form(edit, s, cols, cx));
            } else if let (Some(a), Some(cols)) = (&edit.appearance, &edit.columns) {
                area = area.child(self.appearance_form(edit, a, cols, cx));
            } else if let (Some(g), Some(cols)) = (&edit.grouping, &edit.columns) {
                area = area.child(self.grouping_form(edit, g, cols, cx));
            } else if let Some(cols) = &edit.columns {
                area = area.child(self.columns_form(view, edit, cols, cx));
            } else if edit.adding == Some(Adding::Duplicate) {
                let source = view
                    .data
                    .as_ref()
                    .and_then(|d| d.as_ref().ok())
                    .and_then(|d| d.views.get(view.index))
                    .map(String::as_str)
                    .unwrap_or_default();
                area = area.child(message!("Копируются сохранённые настройки «{source}». Заметки и ссылки останутся прежними.", "Copying saved settings from “{source}”. Notes and links will stay unchanged."));
            } else if let Some(Adding::Empty(active)) = edit.adding {
                let mut kinds = div().flex().flex_wrap().gap_1();
                for kind in ["table", "cards", "list", "kanban"] {
                    kinds = kinds.child(
                        div()
                            .rounded_md()
                            .when(kind == active, |d| d.bg(self.selected()))
                            .child(button(Step::Type(kind))),
                    );
                }
                area = area.child(kinds).child(lang.text(
                    "Новое представление использует общие фильтры базы и показывает имена файлов.",
                    "The new view uses the base filters and shows file names.",
                ));
            } else if self.workspace.recovery_enabled {
                actions = actions.child(button(Step::Previous))
            }
            actions = actions.child(button(Step::Preview))
        }
        area.child(actions)
    }
}
