use super::*;
use std::rc::Rc;

pub(in crate::bases) struct PasteReview {
    plan: PastePlan,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    scroll: ScrollHandle,
    button: std::cell::Cell<Option<bool>>,
}

impl std::ops::Deref for PasteReview {
    type Target = PastePlan;

    fn deref(&self) -> &PastePlan {
        &self.plan
    }
}

impl PasteReview {
    pub(super) fn focused(&self, w: &Window) -> bool {
        self.focus.is_focused(w)
    }
}

impl PastePlan {
    pub(super) fn open(self, w: &mut Window, cx: &mut Context<Desk>) -> Rc<PasteReview> {
        let focus = cx.focus_handle();
        let previous = w.focused(cx);
        focus.focus(w, cx);
        Rc::new(PasteReview {
            plan: self,
            focus,
            previous,
            scroll: ScrollHandle::default(),
            button: Default::default(),
        })
    }
}

pub(crate) struct PastePlan {
    pub(super) editor: Option<cursor::Editor>,
    pub(super) history: Option<history::Step>,
    pub(super) at: Location,
    pub(super) owner: Option<embedded::RangeOwner>,
    pub(super) path: String,
    pub(super) generation: std::sync::Weak<()>,
    pub(super) token: String,
    pub(super) patch: vault::bases::RangePlan,
}

impl Desk {
    pub(super) fn check_paste(&self, plan: &PastePlan, cx: &App) -> vault::Result<()> {
        if plan
            .history
            .as_ref()
            .is_some_and(|step| !self.property_steps.current(step))
        {
            return Err("История свойств изменилась".into());
        }
        if !self.workspace.bases
            || !self.workspace.properties
            || self.review.is_some()
            || self.deleting.is_some()
            || self.move_progress.is_some()
            || self.rename.is_some()
            || cx.has_active_drag()
        {
            return Err("Завершите текущую операцию перед правкой диапазона".into());
        }
        let (view, owner) = self.range_view(plan.at, cx)?;
        if owner != plan.owner {
            return Err("Заметка или блок изменились".into());
        }
        let view = Some(view)
            .filter(|v| {
                v.path == plan.path
                    && (!v.source || plan.patch.recovery_info().is_some())
                    && v.mcp_idle()
                    && plan.generation.ptr_eq(&Arc::downgrade(&v.generation))
            })
            .ok_or("Обновите таблицу")?;
        let revision = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.file_revision())
            .unwrap_or_default();
        if view.mcp_token(revision) != plan.token {
            return Err("Выделение изменилось".into());
        }
        for (path, rev) in plan.patch.selected_notes() {
            if self
                .file_host
                .as_ref()
                .is_some_and(|host| !host.can_edit_cell(path, cx))
            {
                return Err(format!("Проверьте заметку в главном окне · {path}"));
            }
            for tab in self
                .tabs
                .iter()
                .chain(self.linked_sources.values())
                .filter(|t| t.n.path == path)
            {
                let editor = tab.e.read(cx);
                if tab.opening
                    || tab.conflict.is_some()
                    || tab.draft.is_some()
                    || tab.n.rev != rev
                    || self
                        .pending_save
                        .as_ref()
                        .is_some_and(|p| p.contains(tab.e.entity_id()))
                    || !editor.is_editable()
                    || editor.is_composing()
                    || editor.value().as_ref() != tab.n.text
                {
                    return Err(format!("Проверьте и сохраните заметку · {path}"));
                }
            }
        }
        Ok(())
    }

    pub(super) fn plan_paste(
        &self,
        at: Location,
        tsv: &str,
        mode: RangeMode,
        cx: &App,
    ) -> vault::Result<PastePlan> {
        let (view, owner) = self.range_view(at, cx)?;
        let view = Some(view)
            .filter(|v| !v.source && v.mcp_idle() && !v.checking && !v.row_writes.pending())
            .ok_or("Дождитесь обновления таблицы")?;
        let s = view.selection.as_ref().ok_or("Выделите ячейки")?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("База недоступна")?;
        let revision = doc.file_revision().unwrap_or_default();
        let source = if doc.file_revision().is_some() {
            &view.path
        } else {
            &owner.as_ref().ok_or("Откройте заметку")?.origin
        };
        let (range, columns) = if matches!(mode, RangeMode::ToggleCheckbox | RangeMode::EditCursor)
        {
            (s.cursor.0..=s.cursor.0, s.cursor.1..=s.cursor.1)
        } else {
            (s.rows(), s.columns())
        };
        if !s.visible.contains(*range.start()) || !s.visible.contains(*range.end()) {
            return Err("Выделение изменилось. Обновите таблицу".into());
        }
        let ranks = s.visible.ranks(range);
        if ranks.len() > 128 {
            return Err("Выберите до 128 строк".into());
        }
        let mut following = (ranks.end..).map_while(|i| s.visible.get(i));
        let rows = ranks.filter_map(|i| s.visible.get(i)).collect::<Vec<_>>();
        let mut patch = self.v.plan_visible_range(
            source,
            doc,
            &rows,
            columns,
            tsv,
            &self.workspace,
            mode,
            Some(&mut following),
        )?;
        if let Some(host) = &owner {
            for (path, revision) in &host.route {
                patch.bind_owner(path, revision)?;
            }
        }
        let plan = PastePlan {
            history: None,
            path: view.path.clone(),
            generation: Arc::downgrade(&view.generation),
            token: view.mcp_token(revision),
            at,
            owner,
            editor: None,
            patch,
        };
        self.check_paste(&plan, cx)?;
        Ok(plan)
    }

    fn plan_range_recovery(&self, at: Location, keep: bool, cx: &App) -> vault::Result<PastePlan> {
        let (view, owner) = self.range_view(at, cx)?;
        let view = Some(view)
            .filter(|v| v.mcp_idle() && v.data.is_some())
            .ok_or("Откройте базу и завершите правку")?;
        let revision = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.file_revision())
            .unwrap_or_default();
        let plan = PastePlan {
            history: None,
            path: view.path.clone(),
            generation: Arc::downgrade(&view.generation),
            token: view.mcp_token(revision),
            at,
            owner,
            editor: None,
            patch: self.v.plan_range_recovery(keep)?,
        };
        self.check_paste(&plan, cx)?;
        Ok(plan)
    }

    pub(crate) fn mcp_plan_range_recovery(
        &self,
        a: &Value,
        cx: &App,
    ) -> Result<(PastePlan, Value), &'static str> {
        let at = self.mcp_range_location(a, cx)?;
        if at.is_none() && !self.base.as_ref().is_some_and(|v| a["path"] == v.path) {
            return Err("Focus the named Base first");
        }
        let keep = match a["action"].as_str() {
            Some("restore") => false,
            Some("keep") => true,
            _ => return Err("Choose restore or keep"),
        };
        let plan = self.plan_range_recovery(at, keep, cx).map_err(
            |_| "No recoverable journal or workspace busy. Check open notes and properties.",
        )?;
        let review = plan.patch.review();
        Ok((plan, review))
    }

    pub(in crate::bases) fn range_recovery_banner(
        &self,
        at: Location,
        v: &View,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .p_2()
            .rounded_md()
            .gap_2()
            .bg(self.selected())
            .child(lang.text(
                "Прерванная правка диапазона в хранилище",
                "Interrupted range edit in this vault",
            ));
        for (keep, label) in [
            (false, lang.text("Просмотреть откат", "Preview rollback")),
            (true, lang.text("Оставить файлы…", "Keep files…")),
        ] {
            let id = Arc::downgrade(&v.generation);
            bar = bar.child(
                div()
                    .id(if keep { "range-keep" } else { "range-undo" })
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .rounded_md()
                    .bg(self.panel())
                    .child(label)
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        cx.stop_propagation();
                        if !desk
                            .panel_mut(at, &id)
                            .is_some_and(|v| id.ptr_eq(&Arc::downgrade(&v.generation)))
                        {
                            return;
                        }
                        match desk.plan_range_recovery(at, keep, cx) {
                            Ok(plan) => {
                                if let Some(view) = desk.panel_mut(at, &id) {
                                    view.paste = Some(plan.open(w, cx));
                                }
                            }
                            Err(e) => {
                                let pending = desk.v.pending_base_range().unwrap_or(true);
                                if let Some(view) = desk.panel_mut(at, &id) {
                                    view.interrupted_range = pending
                                }
                                desk.status = e;
                            }
                        }
                        cx.notify()
                    })),
            );
        }
        bar
    }

    pub(in crate::bases) fn mcp_range_location(
        &self,
        a: &Value,
        cx: &App,
    ) -> Result<Location, &'static str> {
        let at = if let Some(row) = a.get("embedRow") {
            let row = row.as_u64().ok_or("Missing embedRow")? as usize;
            let host = std::iter::once(Host::Pane(PaneTarget::Active))
                .chain(self.window_blocks.keys().copied().map(Host::Window))
                .find(|&host| {
                    self.range_blocks(host)
                        .and_then(|b| b.get(row))
                        .is_some_and(|v| {
                            let rev = v
                                .data
                                .as_ref()
                                .and_then(|d| d.as_ref().ok())
                                .and_then(|d| d.file_revision())
                                .unwrap_or_default();
                            a["token"] == v.mcp_token(rev)
                        })
                })
                .ok_or("Use the block snapshot from desktop_base_embeds")?;
            let at = Some((host, row));
            let (_, owner) = self
                .range_view(at, cx)
                .map_err(|_| "Refresh the saved owner note and block")?;
            if !owner
                .is_some_and(|host| a["path"] == host.path && a["ownerRevision"] == host.revision)
            {
                return Err("Check owner path and revision");
            }
            at
        } else {
            if a.get("ownerRevision").is_some() {
                return Err("Specify embedRow");
            }

            None
        };
        Ok(at)
    }

    pub(crate) fn mcp_range_cell_plan(
        &self,
        a: &Value,
        cx: &App,
    ) -> Result<(PastePlan, Value), &'static str> {
        if a["operation"] == "moveCard" {
            mcp_session::check_parameters(
                a,
                &[
                    "embedRow",
                    "ownerRevision",
                    "row",
                    "notePath",
                    "noteRevision",
                    "property",
                    "lane",
                    "laneJson",
                ],
            )?;
            let at = self.mcp_range_location(a, cx)?;
            let (view, owner) = self
                .range_view(at, cx)
                .map_err(|_| "Refresh the embedded board")?;
            if at.is_none() {
                self.mcp_base_context(a)?;
            }
            let doc = view
                .data
                .as_ref()
                .and_then(|d| d.as_ref().ok())
                .ok_or("Board unavailable")?;
            let row = a["row"].as_u64().ok_or("Missing card row")? as usize;
            let choice = kanban::expected_lane(doc, a, "lane")?;
            let plan = self
                .kanban_lane_plan(at, row, choice, cx)
                .map_err(|_| "Check card, type and revisions")?;
            if !plan
                .patch
                .targets()
                .any(|(path, rev)| a["notePath"] == path && a["noteRevision"] == rev)
                || !plan
                    .patch
                    .changes()
                    .any(|(_, changes)| changes.len() == 1 && changes[0]["key"] == a["property"])
            {
                return Err("Card target changed");
            }
            let mut review = plan.patch.review();
            review["request"] = a.clone();
            if let Some(owner) = owner {
                review["embed"] = json!({"note":owner.path,"ownerRevision":owner.revision,"row":a["embedRow"],
                    "from":owner.origin,"route":owner.route.iter().map(|(p,r)|json!({"path":p,"revision":r})).collect::<Vec<_>>()});
            }
            return Ok((plan, review));
        }
        mcp_session::check_parameters(
            a,
            &[
                "embedRow",
                "ownerRevision",
                "row",
                "column",
                "property",
                "notePath",
                "noteRevision",
                "startByte",
                "endByte",
                "matched",
                "value",
            ],
        )?;
        let all = match a["operation"].as_str() {
            Some("replaceMatch") => false,
            Some("replaceAllMatches") => true,
            _ => return Err("Use replaceMatch or replaceAllMatches for an embedded search result"),
        };
        let at = self.mcp_range_location(a, cx)?;
        let (view, owner) = self
            .range_view(at, cx)
            .map_err(|_| "Refresh the embedded table")?;
        let owner = owner.ok_or("Specify embedRow and ownerRevision")?;
        let index = |name: &str| {
            a[name]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .ok_or("Expected a non-negative cell index or byte offset")
        };
        let (row, column) = (index("row")?, index("column")?);
        if view.selection.as_ref().map(|s| s.cursor) != Some((row, column)) {
            return Err("Choose this result and refresh the block snapshot first");
        }
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Table unavailable")?;
        let source = if doc.file_revision().is_some() {
            &view.path
        } else {
            &owner.origin
        };
        let draft = self
            .v
            .base_cursor_text(source, doc, row, column, &self.workspace)
            .map_err(|_| "Select a saved, unchanged plain text property")?;
        if a["notePath"] != draft.note.path
            || a["noteRevision"] != draft.note.rev
            || a["property"] != draft.key
        {
            return Err("Refresh the cell and note revision");
        }
        let text = doc
            .table
            .as_ref()
            .ok()
            .and_then(|t| t.rows.get(row))
            .and_then(|r| r.cells.get(column))
            .ok_or("Cell unavailable")?;
        let span = index("startByte")?..index("endByte")?;
        let matched = text
            .get(span.clone())
            .filter(|s| !s.is_empty())
            .ok_or("Expected a nonempty UTF-8 byte range")?;
        if a["matched"] != matched {
            return Err("Cell match changed");
        }
        let replacement = a["value"]
            .as_str()
            .filter(|s| !s.chars().any(char::is_control))
            .ok_or("Expected a single-line replacement")?;
        let mut next = text.clone();
        next.replace_range(span.clone(), replacement);
        let count = if all {
            let count = draft
                .text_repetitions(span.clone())
                .ok_or("Overlapping match")?;
            next = draft
                .repeated_text_value(span, &next)
                .map_err(|_| "Invalid replacement")?;
            count
        } else {
            1
        };
        let plan = self
            .plan_paste(at, &next, RangeMode::EditCursor, cx)
            .map_err(|_| "Check revisions, drafts, value size and property type")?;
        if plan.owner.as_ref() != Some(&owner)
            || plan.patch.selected_notes().next()
                != Some((draft.note.path.as_str(), draft.note.rev.as_str()))
            || !plan
                .patch
                .changes()
                .any(|(_, changes)| changes.len() == 1 && changes[0]["key"] == draft.key)
        {
            return Err("Cell target changed while preparing the plan");
        }
        let mut review = plan.patch.review();
        review["replacementCount"] = count.into();
        review["operation"] = a["operation"].clone();
        review["embed"] = json!({"note":owner.path,"ownerRevision":owner.revision,"row":a["embedRow"],
            "from":owner.origin,"route":owner.route.iter().map(|(p,r)|json!({"path":p,"revision":r})).collect::<Vec<_>>()});
        Ok((plan, review))
    }

    pub(crate) fn mcp_plan_paste(
        &self,
        a: &Value,
        cx: &App,
    ) -> Result<(PastePlan, Value), &'static str> {
        if [
            "property",
            "expression",
            "create",
            "keys",
            "descendingKeys",
            "descending",
            "orderJson",
            "groupFrom",
            "groupTo",
            "rowLimit",
            "clearLimit",
            "commonJson",
            "localJson",
            "cardWidth",
            "aspectPercent",
            "contain",
            "image",
            "marker",
            "indent",
            "separator",
            "pixels",
            "displayNamesJson",
            "kind",
            "index",
        ]
        .iter()
        .any(|k| a.get(*k).is_some())
        {
            return Err("Unexpected definition options for a cell operation");
        }
        let at = self.mcp_range_location(a, cx)?;
        if at.is_none() {
            self.mcp_base_context(a)?;
        }
        if let Some(mode @ ("undo" | "redo")) = a["mode"].as_str() {
            if a.get("tsv").is_some() || a.get("value").is_some() {
                return Err("Omit tsv and value for history");
            }
            let plan = self
                .plan_history(at, mode == "redo", cx)
                .map_err(|_| "History unavailable, changed, or notes busy")?;
            let mut review = plan.patch.review();
            review["mode"] = json!(mode);
            if let (Some((_, row)), Some(host)) = (at, &plan.owner) {
                review["embed"] = json!({"note":host.path,"ownerRevision":host.revision,"row":row,"from":host.origin,
                    "route":host.route.iter().map(|(p,r)|json!({"path":p,"revision":r})).collect::<Vec<_>>()});
            }
            return Ok((plan, review));
        }
        let mode = match a.get("mode").and_then(Value::as_str) {
            None | Some("values") => RangeMode::Values,
            Some("appendLists") => RangeMode::AppendLists,
            Some("replaceLists") => RangeMode::ReplaceLists,
            Some("typedValues") => RangeMode::TypedValues,
            Some("repeatValues") => RangeMode::RepeatValues,
            Some("fillDown") => RangeMode::FillDown,
            Some("fillUp") => RangeMode::FillUp,
            Some("fillRight") => RangeMode::FillRight,
            Some("fillLeft") => RangeMode::FillLeft,
            Some("deleteProperties") => RangeMode::DeleteProperties,
            Some("toggleCheckbox") => RangeMode::ToggleCheckbox,
            Some("editCursor") => RangeMode::EditCursor,
            _ => return Err("Unknown range mode"),
        };
        if mode != RangeMode::EditCursor && a.get("value").is_some() {
            return Err("value requires editCursor");
        }
        let input = match (mode, a.get("tsv")) {
            (RangeMode::EditCursor, None) => a["value"].as_str().ok_or("Supply a string value")?,
            (RangeMode::EditCursor, _) => return Err("Use value without tsv for editCursor"),
            (mode, None) if mode.takes_selection_only() => "",
            (mode, _) if mode.takes_selection_only() => {
                return Err("Omit tsv for this mode");
            }
            (_, Some(Value::String(text))) => text.as_str(),
            _ => return Err("TSV required"),
        };
        let plan = self
            .plan_paste(at, input, mode, cx)
            .map_err(|_| "Check dimensions, property types, list syntax, revisions and drafts")?;
        let mut review = plan.patch.review();
        if let (Some((_, row)), Some(host)) = (at, &plan.owner) {
            review["embed"] = json!({"note":host.path,"ownerRevision":host.revision,"row":row,
                "from":host.origin,"route":host.route.iter().map(|(p,r)|json!({"path":p,"revision":r})).collect::<Vec<_>>()});
        }
        Ok((plan, review))
    }

    fn after_base_range(
        &mut self,
        paths: std::collections::BTreeSet<String>,
        cx: &mut Context<Self>,
    ) {
        for tab in self.tabs.iter().chain(self.linked_sources.values()) {
            if paths.contains(&tab.n.path) {
                self.sweep.pending.insert(tab.e.entity_id());
            }
        }
        if let Some(tags) = &mut self.tags {
            tags.invalidate_paths(&paths);
        }
        self.after_notes_changed(paths, cx);
        cx.notify();
    }

    pub(crate) fn apply_paste(
        &mut self,
        plan: &PastePlan,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<vault::bases::RangeOutcome> {
        self.check_paste(plan, cx)?;
        let result = plan.patch.apply(&self.v, &self.workspace);
        if result.is_ok() {
            if let Some(entry) = plan.patch.history() {
                self.property_steps.record(entry, plan.history.as_ref());
            } else {
                self.property_steps = Default::default();
            }
        }
        let paths = plan
            .patch
            .targets()
            .map(|(p, _)| p.to_owned())
            .collect::<std::collections::BTreeSet<_>>();
        // A failed batch may have published a subset before recovery. Re-read
        // all planned targets, including in the owner of a detached Base.
        if !paths.is_empty() {
            if let Some(host) = &self.file_host {
                host.with_owner(move |desk, _, cx| desk.after_base_range(paths, cx), cx);
            } else {
                self.after_base_range(paths, cx);
            }
        }
        if let Some(at) = plan.at {
            if let Some(v) = self.panel_mut(Some(at), &plan.generation) {
                let index = v.index;
                if let Some(s) = v.selection.as_ref().filter(|s| s.focus.is_focused(w)) {
                    v.history_focus = Some(s.focus.clone());
                }
                self.inline_reload(at, &plan.generation, Some(index), cx);
            }
        } else {
            self.bases = self.base_states();
            if let Some(state) = self.bases.iter().find(|s| s.path == plan.path) {
                self.base = Some(self.load_base(state, cx));
            }
            self.view_focus.focus(w, cx);
        }
        if self.term.is_empty()
            && matches!(
                self.explorer_order(),
                vault::TreeOrder::Name | vault::TreeOrder::Reverse
            )
        {
            self.refresh(cx);
        }
        cx.notify();
        result
    }

    pub(super) fn preview_paste(
        &mut self,
        at: Location,
        generation: &std::sync::Weak<()>,
        mode: RangeMode,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = if mode.takes_selection_only() {
            String::new()
        } else if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
            text
        } else {
            self.status = self
                .appearance
                .language
                .text("В буфере нет текста", "Clipboard contains no text")
                .into();
            cx.notify();
            return;
        };
        match self.plan_paste(at, &text, mode, cx) {
            Ok(plan) => {
                if let Some(v) = self.panel_mut(at, &plan.generation) {
                    v.paste = Some(plan.open(w, cx));
                }
            }
            Err(message) => {
                let pending = self.v.pending_base_range().unwrap_or(true);
                if let Some(v) = self.panel_mut(at, generation) {
                    v.interrupted_range = pending
                }
                self.status = message
            }
        }
        cx.notify();
    }

    fn finish_paste(
        &mut self,
        plan: &Rc<PasteReview>,
        apply: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self
            .panel_mut(plan.at, &plan.generation)
            .filter(|v| v.paste.as_ref().is_some_and(|p| Rc::ptr_eq(p, plan)))
        else {
            return;
        };
        view.paste = None;
        if view.selection.is_none() && plan.focused(w) {
            if let Some(previous) = plan.previous.as_ref() {
                previous.focus(w, cx);
            } else {
                w.blur(cx);
            }
        }
        if let Some(s) = &mut view.selection {
            if !apply && let Some(edit) = &plan.editor {
                s.editor = Some(edit.clone());
                edit.focus.focus(w, cx);
            } else {
                s.focus.focus(w, cx);
            }
        }
        if apply {
            let lang = self.appearance.language;
            self.status = match self.apply_paste(plan, w, cx) {
                Ok(out) if out.archived => lang
                    .text(
                        "Журнал архивирован, файлы не изменены",
                        "Journal archived, files unchanged",
                    )
                    .into(),
                Ok(out) if !out.unresolved.is_empty() => format!(
                    "{} · {}   {} · {}",
                    lang.text("Восстановлено", "Restored"),
                    out.changed,
                    lang.text("Требуют проверки", "Need review"),
                    out.unresolved.len()
                ),
                Ok(out) => format!(
                    "{} · {}",
                    lang.text("Изменено заметок", "Notes updated"),
                    out.changed
                ),
                Err(e) => e,
            };
        }
        cx.notify()
    }

    pub(in crate::bases) fn paste_panel(&self, plan: &Rc<PasteReview>, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let review = plan;
        let mut list = div()
            .id("paste-rows")
            .track_scroll(&review.scroll)
            .overflow_scroll()
            .flex_1()
            .min_h_0()
            .p_2()
            .text_sm();
        if let Some(host) = &plan.owner {
            list = list.child(
                div().py_2().child(
                    host.route
                        .iter()
                        .map(|(p, _)| p.as_str())
                        .collect::<Vec<_>>()
                        .join(" → "),
                ),
            );
        }
        if let Some(count) = plan.editor.as_ref().and_then(|e| e.replacement_count) {
            list = list.child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                "{} · {}",
                lang.text("Точные замены в ячейке", "Exact replacements in cell"),
                count
            )));
        }
        if let Some(area) = plan.patch.paste_area() {
            let from = area.rows[0];
            let to = *area.rows.last().unwrap();
            let skipped = to - from + 1 - area.rows.len();
            let description = format!(
                "{} {} × {} → {} × {} · {} {}–{} · {} {}–{}",
                lang.text("Вставка", "Paste"),
                area.source_rows,
                area.source_columns,
                area.rows.len(),
                area.column_keys.len(),
                lang.text("Строки", "Rows"),
                from + 1,
                to + 1,
                lang.text("Столбцы", "Columns"),
                area.first_column + 1,
                area.first_column + area.column_keys.len()
            );
            list = list
                .child(
                    div()
                        .py_2()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(description),
                )
                .child(div().child(area.column_keys.join(" · ")));
            if area.expanded {
                list = list.child(div().py_1().child(lang.text(
                    "Вставка выходит за пределы выбранной ячейки.",
                    "Paste extends beyond the selected cell.",
                )));
            }
            if skipped > 0 {
                list = list.child(div().child(format!(
                    "{} · {skipped}",
                    lang.text("Пропущено скрытых строк", "Hidden rows skipped")
                )));
            }
        }
        if let Some((source, _)) = plan.patch.fill_source() {
            list = list.child(div().py_2().child(format!(
                "{} · {source}",
                lang.text(
                    "Исходная заметка останется без изменений",
                    "Source note will remain unchanged"
                )
            )));
        }
        if let Some(key) = plan.patch.fill_source_key() {
            list = list.child(div().py_2().child(format!(
                "{} · {key}",
                lang.text(
                    "В каждой заметке копируется значение свойства",
                    "Each note uses its own value from"
                )
            )));
        }
        let mut title = match plan.patch.mode() {
            Some(RangeMode::TypedValues) => lang.text("Вставить с типами", "Paste with types"),
            Some(RangeMode::RepeatValues) => lang.text(
                "Повторить образец по выделению",
                "Repeat pattern across selection",
            ),
            Some(RangeMode::FillRight) => {
                lang.text("Заполнить из левого столбца", "Fill from the left column")
            }
            Some(RangeMode::FillLeft) => {
                lang.text("Заполнить из правого столбца", "Fill from the right column")
            }
            Some(RangeMode::FillDown) => {
                lang.text("Заполнить из верхней строки", "Fill from the top row")
            }
            Some(RangeMode::FillUp) => {
                lang.text("Заполнить из нижней строки", "Fill from the bottom row")
            }
            Some(RangeMode::EditCursor) => {
                lang.text("Проверьте изменение свойства", "Review property change")
            }
            Some(RangeMode::ToggleCheckbox) => lang.text("Изменить флажок", "Toggle checkbox"),
            Some(RangeMode::DeleteProperties) => lang.text(
                "Проверьте удаление свойств из заметок",
                "Review property removal from notes",
            ),
            Some(RangeMode::AppendLists) => {
                lang.text("Проверьте дополнение списков", "Review list additions")
            }
            Some(RangeMode::ReplaceLists) => {
                lang.text("Проверьте замену списков", "Review list replacements")
            }
            _ => lang.text("Проверьте изменения YAML", "Review YAML edits"),
        };
        let mut confirm = if plan.patch.mode() == Some(RangeMode::DeleteProperties) {
            lang.text("Удалить свойства", "Delete properties")
        } else {
            lang.text("Применить", "Apply")
        };
        if let Some(step) = &plan.history {
            title = lang.text("Проверьте изменения свойств", "Review property changes");
            confirm = if step.redo {
                lang.text("Повторить правку", "Redo edit")
            } else {
                lang.text("Отменить правку", "Undo edit")
            };
        }
        if let Some((source, keep, states)) = plan.patch.recovery_info() {
            title = lang.text("Восстановление диапазона", "Range recovery");
            let explanation = if keep {
                confirm = lang.text("Архивировать журнал", "Archive journal");
                lang.text("Файлы останутся как есть. После архивации откат через эту панель станет недоступен.","Keep all files as they are. Archiving ends recovery through this panel.")
            } else {
                confirm = lang.text("Вернуть исходные значения", "Restore original values");
                lang.text("Откат затронет только точные версии после правки диапазона. При конфликтах и черновиках журнал сохранится.","Only exact versions produced by this edit will be restored. Conflicts and drafts keep the journal open.")
            };
            list = list
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{source:?}")),
                )
                .child(div().py_2().child(explanation));
            for (path, state, _) in states {
                let label = match state.as_str() {
                    "original" => lang.text("Исходная версия", "Original"),
                    "applied" => lang.text("Изменения применены", "Edited"),
                    "draft" => lang.text("Пропуск из-за черновика", "Skipped due to draft"),
                    "conflict" => lang.text("Конфликт", "Conflict"),
                    _ => lang.text("Недоступно", "Unavailable"),
                };
                list = list.child(div().child(format!("{label} · {path:?}")));
            }
        }
        let items: Vec<_> = if let Some(area) = plan.patch.paste_area() {
            let changes = plan
                .patch
                .changes()
                .collect::<std::collections::BTreeMap<_, _>>();
            area.rows
                .iter()
                .zip(&area.row_paths)
                .enumerate()
                .map(|(i, (&row, path))| {
                    let edits = changes.get(path.as_str()).copied().unwrap_or_default();
                    let mut label = format!("{} · {path:?}", row + 1);
                    if area.source_rows > 1 && area.rows.len() > area.source_rows {
                        label.push_str(&format!(
                            " · {} {}",
                            lang.text("Строка образца", "Pattern row"),
                            i % area.source_rows + 1
                        ));
                    }
                    if edits.is_empty() {
                        label.push_str(lang.text(" · Без изменений", " · Unchanged"));
                    }
                    (label, edits)
                })
                .collect()
        } else {
            plan.patch
                .changes()
                .map(|(path, edits)| (format!("{path:?}"), edits))
                .collect()
        };
        let count = plan.patch.change_count();
        for (label, changes) in items {
            list = list.child(
                div()
                    .mt_2()
                    .bg(self.panel())
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(label),
            );
            for patch in changes {
                let key = patch["key"].as_str().unwrap_or_default();
                let kind = patch["type"]
                    .as_str()
                    .map(|t| format!(" · {t}"))
                    .unwrap_or_default();
                let mut row = div()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(self.chrome_line())
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{key}{kind}")),
                    );
                // Keep the escaped YAML fragments, including whitespace and line endings.
                for (field, caption) in [
                    ("before", lang.text("Было", "Before")),
                    ("after", lang.text("Стало", "After")),
                ] {
                    row = row.child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(60.))
                                    .flex_none()
                                    .text_color(self.muted_text())
                                    .child(caption),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .map(crate::fonts::code_style)
                                    .child(patch[field].to_string()),
                            ),
                    );
                }
                list = list.child(row);
            }
        }
        let mut bar = div()
            .flex()
            .flex_wrap()
            .flex_none()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_sm().text_color(self.muted_text()).child(format!(
                        "{} · {}    {} · {count}",
                        lang.text("Заметки", "Notes"),
                        plan.patch.targets().count(),
                        lang.text("Изменения", "Changes")
                    ))),
            );
        let cancel = if plan.editor.is_some() {
            lang.text("К вводу", "Back to editing")
        } else {
            lang.text("Отмена", "Cancel")
        };
        for (apply, label) in [(false, cancel), (true, confirm)] {
            let held = plan.clone();
            bar = bar.child(
                div()
                    .id(if apply { "apply-paste" } else { "cancel-paste" })
                    .role(Role::Button)
                    .aria_label(label)
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .border_1()
                    .border_color(if review.button.get() == Some(apply) {
                        self.accent()
                    } else {
                        self.chrome_line()
                    })
                    .when(review.button.get() == Some(apply), |d| d.underline())
                    .when(apply, |d| d.bg(self.accent()).text_color(rgb(0xffffff)))
                    .when(!apply, |d| d.hover(|d| d.bg(self.chrome_hover())))
                    .child(label)
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        cx.stop_propagation();
                        desk.finish_paste(&held, apply, w, cx)
                    })),
            );
        }
        let held = plan.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .p_2()
            .gap_2()
            .track_focus(&review.focus)
            .on_key_down(cx.listener(move |desk, e: &KeyDownEvent, w, cx| {
                let review = &held;
                let mods = e.keystroke.modifiers;
                if mods.control || mods.platform || mods.alt || !held.focused(w) {
                    return;
                }
                let scroll = &review.scroll;
                let mut pos = scroll.offset();
                let max = scroll.max_offset();
                let page = (scroll.bounds().size.height - px(32.)).max(px(24.));
                let key = e.keystroke.key.as_str();
                match key {
                    "escape" | "enter" | "space" => {
                        cx.stop_propagation();
                        w.prevent_default();
                        let choice = if key == "escape" {
                            Some(false)
                        } else {
                            review.button.get()
                        };
                        if !e.is_held
                            && let Some(apply) = choice
                        {
                            desk.finish_paste(&held, apply, w, cx);
                        }
                        return;
                    }
                    "tab" => {
                        let next = match (review.button.get(), mods.shift) {
                            (None, reverse) => Some(reverse),
                            (Some(false), false) => Some(true),
                            (Some(true), true) => Some(false),
                            _ => None,
                        };
                        review.button.set(next);
                    }
                    "home" => pos = point(px(0.), px(0.)),
                    "end" => pos.y = -max.y,
                    "pageup" => pos.y += page,
                    "pagedown" => pos.y -= page,
                    "up" => pos.y += px(28.),
                    "down" => pos.y -= px(28.),
                    "left" => pos.x += px(40.),
                    "right" => pos.x -= px(40.),
                    _ => return,
                }
                if key != "tab" {
                    review.button.set(None);
                    scroll.set_offset(point(
                        pos.x.clamp(-max.x, px(0.)),
                        pos.y.clamp(-max.y, px(0.)),
                    ));
                }
                cx.stop_propagation();
                w.prevent_default();
                cx.notify();
            }))
            .child(bar)
            .child(list)
    }
}

impl Desk {
    fn kanban_lane_plan(
        &self,
        at: Location,
        row: usize,
        choice: usize,
        cx: &App,
    ) -> vault::Result<PastePlan> {
        let (view, owner) = self.range_view(at, cx)?;
        if view.source || !view.mcp_idle() || view.selection.is_some() || view.row_writes.pending()
        {
            return Err("Обновите доску".into());
        }
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("База недоступна")?;
        let source = if doc.file_revision().is_some() {
            &view.path
        } else {
            &owner.as_ref().ok_or("Откройте блок базы")?.origin
        };
        let mut patch = self
            .v
            .plan_kanban_move(source, doc, row, choice, &self.workspace)?;
        if let Some(host) = &owner {
            for (path, revision) in &host.route {
                patch.bind_owner(path, revision)?;
            }
        }
        let plan = PastePlan {
            history: None,
            path: view.path.clone(),
            generation: Arc::downgrade(&view.generation),
            token: view.mcp_token(doc.file_revision().unwrap_or_default()),
            at,
            owner,
            editor: None,
            patch,
        };
        self.check_paste(&plan, cx)?;
        Ok(plan)
    }

    pub(in crate::bases) fn preview_lane_move(
        &mut self,
        at: Location,
        row: usize,
        choice: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.kanban_lane_plan(at, row, choice, cx) {
            Ok(plan) => {
                if let Some(v) = self.panel_mut(at, &plan.generation) {
                    v.paste = Some(plan.open(w, cx));
                }
            }
            Err(error) => self.status = error,
        }
        cx.notify();
    }
}
