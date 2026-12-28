use super::*;
use std::rc::Rc;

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
            .filter(|v| !v.source && v.mcp_idle() && !v.checking)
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
        let ranks = s.visible.ranks(range);
        if ranks.len() > 128 {
            return Err("Выберите до 128 строк".into());
        }
        let rows = ranks.filter_map(|i| s.visible.get(i)).collect::<Vec<_>>();
        let mut patch =
            self.v
                .plan_base_range_mode(source, doc, &rows, columns, tsv, &self.workspace, mode)?;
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
                                    view.paste = Some(Rc::new(plan))
                                }
                                if at.is_none() {
                                    desk.view_focus.focus(w, cx);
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

    pub(super) fn mcp_range_location(&self, a: &Value, cx: &App) -> Result<Location, &'static str> {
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

    pub(crate) fn mcp_plan_paste(
        &self,
        a: &Value,
        cx: &App,
    ) -> Result<(PastePlan, Value), &'static str> {
        if ["property", "expression", "create","keys","descendingKeys","descending","orderJson","rowLimit","clearLimit","commonJson","localJson","cardWidth","aspectPercent","contain","image","marker","indent","separator","pixels","displayNamesJson","kind","index"]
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
            (RangeMode::DeleteProperties | RangeMode::ToggleCheckbox, None) => "",
            (RangeMode::DeleteProperties | RangeMode::ToggleCheckbox, _) => {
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
            .map(|(p, _)| p)
            .collect::<std::collections::BTreeSet<_>>();
        for tab in self.tabs.iter().chain(self.linked_sources.values()) {
            if paths.contains(tab.n.path.as_str()) {
                self.sweep.pending.insert(tab.e.entity_id());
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
        self.refresh(cx);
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
        let text = if matches!(
            mode,
            RangeMode::DeleteProperties | RangeMode::ToggleCheckbox
        ) {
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
                    v.paste = Some(Rc::new(plan));
                    if let Some(s) = &v.selection {
                        s.focus.focus(w, cx)
                    }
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
        plan: &Rc<PastePlan>,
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

    pub(in crate::bases) fn paste_panel(
        &self,
        view: &View,
        plan: &Rc<PastePlan>,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let mut list = div()
            .id("paste-rows")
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
        let mut title = match plan.patch.mode() {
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
                lang.text("Откат затронет только точные версии после правки диапазона. При конфликтах журнал сохранится.","Only exact versions produced by this edit will be restored. Conflicts keep the journal open.")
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
                    "conflict" => lang.text("Конфликт", "Conflict"),
                    _ => lang.text("Недоступно", "Unavailable"),
                };
                list = list.child(div().child(format!("{label} · {path:?}")));
            }
        }
        for (path, changes) in plan.patch.changes() {
            list = list.child(
                div()
                    .mt_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{path:?}")),
            );
            for patch in changes {
                list = list.child(
                    div()
                        .pl_2()
                        .font_family(crate::fonts::mono())
                        .child(format!(
                            "{}   {}  →  {}",
                            patch["key"], patch["before"], patch["after"]
                        )),
                );
            }
        }
        let mut bar = div()
            .flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .child(format!("{} · {}", title, plan.patch.targets().count())),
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
                    .when(apply, |d| d.bg(self.accent()).text_color(rgb(0xffffff)))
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
            .when_some(view.selection.as_ref(), |d, s| d.track_focus(&s.focus))
            .on_key_down(cx.listener(move |desk, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    w.prevent_default();
                    desk.finish_paste(&held, false, w, cx)
                }
            }))
            .child(bar)
            .child(list)
    }
}
