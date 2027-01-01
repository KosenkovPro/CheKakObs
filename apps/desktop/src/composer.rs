use super::*;
mod changes;
mod mcp;
mod views;
pub(super) use changes::Changes;
pub(super) use mcp::versions;
const LIMIT: usize = 32;

use vault::{ComposeRequest, Composition, PlacementMode};

impl Desk {
    pub(super) fn begin_composition(
        &mut self,
        extract: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.enabled(&Cmd::Compose(extract)) {
            return;
        }
        if let Some(t) = self.tabs.get(self.active) {
            self.compose_editor(t.e.entity_id(), extract, w, cx);
        }
    }

    pub(super) fn compose_outline(
        &mut self,
        editor: EntityId,
        window: Option<AnyWindowHandle>,
        title: String,
        rename: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        let stale = lang.text(
            "Раздел изменился. Повторите выбор",
            "Section changed. Select it again",
        );
        let tab = self
            .tabs
            .iter()
            .find(|t| t.e.entity_id() == editor)
            .ok_or(stale)?;
        let field = tab.e.read(cx);
        let range = field.selected_range();
        if rename.is_none()
            && (field.selection_summary().0 != 1
                || range.is_empty()
                || field
                    .committed_text()
                    .slice(range.clone())
                    .to_string()
                    .trim()
                    .is_empty())
        {
            return Err(lang
                .text(
                    "В разделе нет текста для извлечения",
                    "No text to extract in this section",
                )
                .into());
        }
        if let Some(handle) = window {
            // The picker lives in the main window. Recheck the exact selected
            // buffer after the detached window has finished its event.
            let expected = field.committed_text().clone();
            let path = tab.n.path.clone();
            let revision = tab.n.rev.clone();
            let parent = self.settings_owner;
            let desk = cx.weak_entity();
            w.defer(cx, move |_, cx| {
                let _ = parent.update(cx, |_, main, cx| {
                    let _ = desk.update(cx, |d, cx| {
                        if !d.window_tab(handle).is_some_and(|t| {
                            let e = t.e.read(cx);
                            t.e.entity_id() == editor
                                && t.n.path == path
                                && t.n.rev == revision
                                && !t.opening
                                && t.conflict.is_none()
                                && !e.is_composing()
                                && e.is_editable()
                                && e.selection_summary().0 == 1
                                && e.selected_range() == range
                                && e.committed_text() == &expected
                        }) || d.mcp_dialog_open()
                            || d.jump_busy(cx)
                            || cx.has_active_drag()
                        {
                            d.status = stale.into();
                        } else {
                            d.compose_with_title(
                                editor,
                                rename.is_none(),
                                Some(&title),
                                rename,
                                main,
                                cx,
                            );
                            if d.picker
                                .as_ref()
                                .is_some_and(|p| p.composition_editor == Some(editor))
                            {
                                main.activate_window();
                            }
                        }
                        cx.notify();
                    });
                });
            });
        } else {
            self.compose_with_title(editor, rename.is_none(), Some(&title), rename, w, cx);
            if !self
                .picker
                .as_ref()
                .is_some_and(|p| p.composition_editor == Some(editor))
            {
                return Err(lang
                    .text(
                        "Не удалось открыть компоновщик. Проверьте состояние заметки",
                        "Could not open Note Composer. Check the note state",
                    )
                    .into());
            }
        }
        Ok(())
    }

    pub(super) fn compose_editor(
        &mut self,
        editor: EntityId,
        extract: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.compose_with_title(editor, extract, None, None, w, cx);
    }

    fn compose_with_title(
        &mut self,
        editor: EntityId,
        extract: bool,
        title: Option<&str>,
        rename: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.composer
            || self.move_progress.is_some()
            || self.review.is_some()
            || self.picker.is_some()
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.file_host.is_some()
            || !self.sync(w, cx)
        {
            return;
        }
        let Some(t) = self.tabs.iter().find(|t| t.e.entity_id() == editor) else {
            return;
        };
        if t.conflict.is_some() || t.opening {
            self.status = self
                .appearance
                .language
                .text(
                    "Дождитесь открытия окна и разрешите конфликт",
                    "Wait for the window to open and resolve the conflict",
                )
                .into();
            return;
        }
        if let Some(row) = rename
            && (!t.e.read(cx).is_editable()
                || t.e.read(cx).is_composing()
                || t.e.read(cx).value().as_ref() != t.n.text
                || !vault::outline(&t.n.text)
                    .iter()
                    .any(|h| h.row == row && Some(h.title.as_str()) == title))
        {
            return;
        }
        let selection = if extract {
            let e = t.e.read(cx);
            let range = e.selected_range();
            if e.selections().len() != 1 || range.is_empty() {
                self.status = self
                    .appearance
                    .language
                    .text(
                        "Выделите один фрагмент заметки",
                        "Select one passage in the note",
                    )
                    .into();
                return;
            }
            Some(range)
        } else {
            None
        };
        let suggestion = selection.as_ref().and_then(|range| {
            let first = t.n.text.get(range.clone())?.trim_start().lines().next()?;
            self.v.composition_destination(
                title.unwrap_or(first),
                &self.workspace.new_note_folder,
                &t.n.path,
            )
        });
        let req = ComposeRequest {
            heading: rename.map(|row| (row, title.unwrap_or_default().to_owned())),
            from: t.n.path.clone(),
            rev: t.n.rev.clone(),
            to: if rename.is_some() {
                t.n.path.clone()
            } else {
                String::new()
            },
            selection,
            mode: PlacementMode::Append,
            replacement: if rename.is_some() {
                vault::Replacement::Empty
            } else {
                self.workspace.extract_replacement
            },
            template: if rename.is_some() {
                String::new()
            } else {
                self.workspace.journal.composer_template.clone()
            },
        };
        self.start_picker(picker::Mode::Compose(req), w, cx);
        if let Some(p) = &mut self.picker {
            p.composition_editor = Some(editor);
            p.composition_suggestion = suggestion;
            if rename.is_some() {
                p.input.update(cx, |field, cx| {
                    let len = field.value().len();
                    field.set_selected_range(0..len, cx);
                });
            }
        }
    }

    pub(super) fn use_composition_suggestion(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let p = self
            .picker
            .as_ref()
            .filter(|p| {
                matches!(p.mode, picker::Mode::Compose(_)) && p.review.is_none() && !p.pending
            })
            .ok_or("Wait for destination input")?;
        let path = p
            .composition_suggestion
            .clone()
            .ok_or("No suggested destination")?;
        if p.input.read(cx).is_composing() || !p.input.read(cx).value().is_empty() {
            return Err("Clear the destination first");
        }
        let stem = path.rfind('/').map_or(0, |i| i + 1)..path.len() - 3;
        p.input.update(cx, |field, cx| {
            field.set_value(path.clone(), w, cx);
            field.focus(w, cx);
            field.set_selected_range(stem, cx);
        });
        self.filter_picker(path, 0, cx);
        Ok(())
    }

    pub(super) fn plan_heading_rename(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.picker else { return };
        let picker::Mode::Compose(req) = &p.mode else {
            return;
        };
        let Some((row, _)) = &req.heading else { return };
        let input = p.input.read(cx);
        if p.pending
            || p.review.is_some()
            || input.is_composing()
            || !p.destination_query_matches(input.value().as_ref())
        {
            return;
        }
        let mut next = req.clone();
        next.heading = Some((*row, input.value().trim().to_owned()));
        self.plan_candidate(next, cx);
    }

    pub(super) fn prepare_composition(
        &mut self,
        mut path: String,
        mode: PlacementMode,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let picker::Mode::Compose(request) = &p.mode else {
            return;
        };
        let input = p.input.read(cx);
        if p.pending
            || p.review.is_some()
            || input.is_composing()
            || !p.destination_query_matches(input.value().as_ref())
        {
            return;
        }
        if request.heading.is_some() {
            return;
        }
        if path.is_empty() || path.ends_with('/') {
            p.error = self
                .appearance
                .language
                .text("Введите имя заметки", "Enter a note name")
                .into();
            cx.notify();
            return;
        }
        if !path.to_ascii_lowercase().ends_with(".md") {
            path.push_str(".md")
        }
        let mut req = request.clone();
        req.mode = mode;
        req.to = path.strip_prefix("./").unwrap_or(&path).into();
        p.remember_destination(&req.to);
        self.plan_candidate(req, cx);
    }
    fn plan_candidate(&mut self, req: ComposeRequest, cx: &mut Context<Self>) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        p.composition_generation += 1;
        p.composition_diff = None;
        p.composition_changes = None;
        p.pending = true;
        p.rows.clear();
        p.error.clear();
        p.review = None;
        p.composition_page = 0;
        p.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        p.cancel = Arc::default();
        let token = p.cancel.clone();
        cx.notify();
        let v = self.v.clone();
        let format = self.workspace.links;
        let profile = req.heading.is_some().then(|| self.workspace.clone());
        let cancel = token.clone();
        let task = cx.background_executor().spawn(async move {
            v.plan_composition_with_marks_until(req, format, profile.as_ref(), || {
                cancel.load(std::sync::atomic::Ordering::Relaxed)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.picker
                    && Arc::ptr_eq(&token, &p.cancel)
                {
                    p.pending = false;
                    match result {
                        Ok(plan) => p.review = Some(plan),
                        Err(e) => s.composition_error(e, cx),
                    }
                    cx.notify()
                }
            });
        })
        .detach()
    }
    fn composition_error(&mut self, message: String, cx: &mut Context<Self>) {
        // Planning clears the list. Requery the same page before restoring the error.
        self.back_to_destinations(cx);
        if let Some(p) = &mut self.picker {
            p.error = message;
        }
        cx.notify();
    }

    pub(super) fn composition_review(
        &self,
        plan: &Composition,
        p: &picker::Picker,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let lang = self.appearance.language;
        let version = p.cancel.clone();
        let req = plan.request();
        let target = match req.mode {
            _ if req.heading.is_some() => lang.text("Заголовок", "Heading"),
            PlacementMode::New => lang.text("Новая заметка", "New note"),
            PlacementMode::Append => lang.text("В конец", "Append"),
            PlacementMode::Prepend => lang.text("В начало", "Prepend"),
        };
        let effect = if req.heading.is_some() {
            lang.text(
                "Обновятся ссылки в Markdown. Canvas и Bases останутся без изменений",
                "Update Markdown links. Canvas and Bases stay unchanged",
            )
        } else if req.selection.is_none() {
            lang.text(
                "Исходная заметка переместится в корзину",
                "The source note will move to trash",
            )
        } else {
            match req.replacement {
                vault::Replacement::Link => lang.text(
                    "На месте выделения останется ссылка",
                    "A link will replace the selection",
                ),
                vault::Replacement::Embed => lang.text(
                    "На месте выделения останется встраивание",
                    "An embed will replace the selection",
                ),
                vault::Replacement::Empty => lang.text(
                    "Выделенный фрагмент будет удалён из источника",
                    "The selection will be removed from the source",
                ),
            }
        };
        let warnings = plan.warnings().len();
        let body = if let Some(changes) = &p.composition_changes {
            self.compose_changes(plan, p, changes, cx)
        } else if let Some((index, part)) = p.composition_diff {
            self.compose_versions(plan, p, index, part, cx)
        } else {
            self.compose_summary(plan, p, cx)
        };
        div()
            .id("compose-review")
            .flex()
            .flex_col()
            .min_h_0()
            .gap_2()
            .child(format!("{target} · {}", req.to))
            .child(effect)
            .when(warnings > 0, |view| {
                view.child(div().text_sm().text_color(self.accent()).child(format!(
                    "{} ({warnings})",
                    lang.text(
                        "Canvas и Bases не изменятся. Предупреждения в начале списка",
                        "Canvas and Bases will stay unchanged. See warnings at the top"
                    )
                )))
            })
            .when(req.heading.is_none(), |view| {
                view.child(self.compose_options(req, p, cx))
            })
            .child(body)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .id("compose-commit")
                            .cursor_pointer()
                            .bg(rgb(0x7253b3))
                            .text_color(rgb(0xffffff))
                            .rounded_md()
                            .py_2()
                            .px_3()
                            .child(if req.heading.is_some() {
                                lang.text("Переименовать", "Rename")
                            } else if req.selection.is_none() {
                                lang.text("Объединить", "Merge")
                            } else {
                                lang.text("Извлечь", "Extract")
                            })
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.picker
                                    .as_ref()
                                    .is_some_and(|p| Arc::ptr_eq(&version, &p.cancel))
                                {
                                    s.confirm_composition(w, cx)
                                }
                            })),
                    )
                    .child(
                        self.compose_action(
                            "compose-back",
                            (if req.heading.is_some() {
                                lang.text("К названию", "Edit title")
                            } else {
                                lang.text("К списку", "Back to list")
                            })
                            .into(),
                            p,
                            ReviewAction::Back,
                            cx,
                        ),
                    )
                    .child(
                        div()
                            .id("compose-cancel")
                            .cursor_pointer()
                            .py_2()
                            .px_3()
                            .child(lang.text("Отмена", "Cancel"))
                            .on_click(cx.listener(|s, _, w, cx| s.dismiss_picker(w, cx))),
                    ),
            )
    }
    fn ready_to_compose(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.wait_for_recovery(cx)
            || self.move_progress.is_some()
            || self.review.is_some()
            || !self.workspace.composer
            || !self.sync(w, cx)
        {
            return false;
        }
        if self.tabs.iter().any(|t| t.opening || t.conflict.is_some()) {
            self.status = self
                .appearance
                .language
                .text(
                    "Дождитесь открытия окон и разрешите конфликты",
                    "Wait for windows to open and resolve conflicts",
                )
                .into();
            cx.notify();
            return false;
        }
        true
    }
    pub(super) fn confirm_composition(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.ready_to_compose(w, cx) {
            return;
        }
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if p.input.read(cx).is_composing() {
            return;
        }
        let Some(plan) = p.review.take() else { return };
        let req = plan.request().clone();
        if plan.link_format() != self.workspace.links {
            self.composition_error(
                self.appearance
                    .language
                    .text(
                        "Изменился формат ссылок. Повторите выбор",
                        "Link format changed. Select again",
                    )
                    .into(),
                cx,
            );
            return;
        }
        if !self.tabs.iter().any(|t| {
            p.composition_editor == Some(t.e.entity_id())
                && t.n.path == req.from
                && t.n.rev == req.rev
                && req.selection.as_ref().is_none_or(|r| {
                    t.e.read(cx).selections().len() == 1 && t.e.read(cx).selected_range() == *r
                })
        }) {
            self.composition_error(
                self.appearance
                    .language
                    .text(
                        "Источник или выделение изменились. Повторите команду",
                        "Source or selection changed. Repeat the command",
                    )
                    .into(),
                cx,
            );
            return;
        }
        let dialog = self.picker.take();
        let profile = req.heading.is_some().then(|| self.workspace.clone());
        let previous = self.v.clone();
        self.write_vault(
            self.appearance
                .language
                .text(
                    "Повторная проверка ссылок и сохранение заметок…",
                    "Rechecking links and saving notes…",
                )
                .into(),
            move |v| {
                // Journal probes can read the entire previous transaction.
                // Keep those reads off the window thread as well.
                match v.apply_composition_with_marks(plan, profile.as_ref()) {
                    Ok(update) => Ok((req, profile, update)),
                    Err(e) => Err((
                        e,
                        v.pending_composition() == Ok(false) && v.pending_rename() == Ok(false),
                    )),
                }
            },
            move |s, result, w, cx| {
                let result = result.map(|(req, profile, update)| {
                    let warning = s.save_heading_marks(profile.as_ref(), update);
                    s.composed(req, false, &previous, warning, w, cx)
                });
                if let Some(receipt) = &mut s.composition_write {
                    receipt.finish(result.clone().map_err(|(e, _)| e.clone()));
                }
                match result {
                    Ok(_) => {}
                    Err((e, true)) => {
                        s.picker = dialog;
                        s.back_to_destinations(cx);
                        if let Some(p) = &mut s.picker {
                            p.error = format!(
                                "{e}. {}",
                                s.appearance.language.text(
                                    "Выберите назначение ещё раз для новой проверки.",
                                    "Choose the destination again to review changes."
                                )
                            );
                            p.input.update(cx, |q, cx| q.focus(w, cx));
                        }
                        s.status = e;
                    }
                    Err((e, false)) => {
                        s.status = e;
                        s.refresh(cx);
                        s.focus_document(w, cx);
                    }
                }
            },
            w,
            cx,
        )
    }
    pub(super) fn undo_composition(
        &mut self,
        expected: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ready_to_compose(w, cx) {
            return;
        }
        let previous = self.v.clone();
        let profile = self.workspace.clone();
        self.write_vault(
            self.appearance
                .language
                .text(
                    "Восстановление заметок и ссылок…",
                    "Restoring notes and links…",
                )
                .into(),
            move |v| {
                v.undo_composition_with_marks(expected.as_deref(), Some(&profile))
                    .map(|(req, update)| (req, profile, update))
            },
            move |s, result, w, cx| {
                let result = result.map(|(req, profile, update)| {
                    let warning = s.save_heading_marks(Some(&profile), update);
                    s.composed(req, true, &previous, warning, w, cx)
                });
                if let Some(receipt) = &mut s.undo_write {
                    receipt.finish(result.clone());
                }
                match result {
                    Ok(_) => {}
                    Err(e) => {
                        s.status = e;
                        s.refresh(cx);
                        s.focus_document(w, cx);
                    }
                }
            },
            w,
            cx,
        )
    }
    fn save_heading_marks(
        &mut self,
        original: Option<&vault::Workspace>,
        update: vault::Result<Option<vault::Workspace>>,
    ) -> String {
        let saved = update.and_then(|next| {
            let Some(next) = next else { return Ok(()) };
            if original != Some(&self.workspace) {
                return Err("Профиль изменился во время записи".into());
            }
            self.v.save_workspace(&self.workspace, &next)?;
            self.workspace = next;
            Ok(())
        });
        saved
            .err()
            .map(|e| format!(" · Закладки разделов не обновлены · {e}"))
            .unwrap_or_default()
    }

    fn composed(
        &mut self,
        req: ComposeRequest,
        undo: bool,
        previous: &Vault,
        mut warning: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let (old, new) = if undo {
            (&req.to, &req.from)
        } else {
            (&req.from, &req.to)
        };
        let editor_warning = if !self.v.contains_note(old) {
            if self.merge_editor_views(old, new, cx) {
                self.moved(old, new, w, cx)
            } else {
                // A late edit still belongs to the removed path. Keep that
                // editor and its links separate from the published result.
                Arc::make_mut(&mut self.v).retain_missing_editor(previous, old);
                let moves = [(old.clone(), new.clone())];
                let mut warning = self.remap_open_paths(&moves, false, cx);
                self.reload_after_move(&[], w, cx);
                warning.push_str(&self.editor_refresh_warning());
                warning
            }
        } else {
            self.reload_after_move(&[], w, cx);
            self.editor_refresh_warning()
        };
        self.open(new.clone(), w, cx);
        self.sync_mirror(w, cx);
        self.close_tags();
        self.status = if undo {
            self.appearance
                .language
                .text("Компоновка отменена", "Composition undone")
                .into()
        } else {
            format!(
                "{new} · {}",
                self.appearance
                    .language
                    .text("Отмена через палитру команд", "Undo via command palette")
            )
        };
        warning.push_str(&editor_warning);
        self.status.push_str(&warning);
        (!warning.is_empty()).then(|| warning.trim_start_matches(" · ").to_owned())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ReviewAction {
    Back,
    Summary,
    Open(usize),
    Region(usize, usize, usize),
    Part(usize, usize),
    Placement(PlacementMode),
    Replace(vault::Replacement),
    Template(bool),
}
pub(crate) const PART: usize = 2048;
fn excerpt(lang: vault::UiLanguage, text: Option<&str>, page: usize) -> String {
    let Some(text) = text else {
        return lang.text("Файла нет", "File does not exist").into();
    };
    if text.is_empty() {
        return lang.text("Пустая заметка", "Empty note").into();
    }
    let boundary = |pos: usize| {
        let mut i = pos.min(text.len());
        while !text.is_char_boundary(i) {
            i -= 1
        }
        i
    };
    let start = boundary(page * PART);
    if start == text.len() {
        return lang.text("Конец текста", "End of text").into();
    }
    text[start..boundary((page + 1) * PART)].to_owned()
}
impl Desk {
    fn compose_action(
        &self,
        id: impl Into<ElementId>,
        label: String,
        p: &picker::Picker,
        action: ReviewAction,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let version = p.cancel.clone();
        div()
            .id(id)
            .text_sm()
            .text_color(self.accent())
            .cursor_pointer()
            .py_1()
            .child(label)
            .on_click(cx.listener(move |s, _, _, cx| {
                let Some(p) = s.picker.as_mut() else { return };
                if !Arc::ptr_eq(&version, &p.cancel) {
                    return;
                }
                let Some(plan) = &p.review else { return };
                match action {
                    ReviewAction::Back => return s.back_to_destinations(cx),
                    ReviewAction::Summary => {
                        p.composition_diff = None;
                        p.composition_changes = None;
                    }
                    ReviewAction::Part(index, page) => {
                        p.composition_changes = None;
                        p.composition_diff = Some((index, page));
                    }
                    ReviewAction::Open(index) => {
                        let _ = s.show_composition_change(index, 0, 0, cx);
                        return;
                    }
                    ReviewAction::Region(file, index, page) => {
                        let _ = s.show_composition_change(file, index, page, cx);
                        return;
                    }
                    choice => {
                        let mut req = plan.request().clone();
                        let picker::Mode::Compose(original) = &p.mode else {
                            return;
                        };
                        match choice {
                            ReviewAction::Placement(mode) => req.mode = mode,
                            ReviewAction::Replace(value) => req.replacement = value,
                            ReviewAction::Template(on) => {
                                req.template = if on {
                                    original.template.clone()
                                } else {
                                    String::new()
                                }
                            }
                            _ => return,
                        }
                        return s.plan_candidate(req, cx);
                    }
                }
                cx.notify()
            }))
    }
    fn compose_options(&self, req: &ComposeRequest, p: &picker::Picker, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        use vault::Replacement::*;
        let mut bar = div().flex().flex_wrap().gap_3().items_center().text_sm();
        if req.mode != PlacementMode::New {
            let (label, next) = if req.mode == PlacementMode::Append {
                (
                    lang.text("Вставить в начало", "Prepend"),
                    PlacementMode::Prepend,
                )
            } else {
                (
                    lang.text("Вставить в конец", "Append"),
                    PlacementMode::Append,
                )
            };
            bar = bar.child(self.compose_action(
                "place",
                label.into(),
                p,
                ReviewAction::Placement(next),
                cx,
            ));
        } else if let picker::Mode::Compose(original) = &p.mode
            && !original.template.is_empty()
        {
            let on = req.template.is_empty();
            let label = if on {
                format!(
                    "{} · {}",
                    lang.text("Применить шаблон", "Apply template"),
                    original.template
                )
            } else {
                format!(
                    "{} · {}",
                    lang.text("Отключить шаблон", "Disable template"),
                    req.template
                )
            };
            bar = bar.child(self.compose_action(
                "template",
                label,
                p,
                ReviewAction::Template(on),
                cx,
            ));
        }
        if req.selection.is_some() {
            bar = bar.child(lang.text("Оставить", "Replace selection with"));
            for (id, label, value) in [
                ("link", lang.text("Ссылку", "Link"), Link),
                ("embed", lang.text("Встраивание", "Embed"), Embed),
                ("empty", lang.text("Ничего", "Nothing"), Empty),
            ] {
                bar = if value == req.replacement {
                    bar.child(div().rounded_md().bg(self.selected()).p_1().child(label))
                } else {
                    bar.child(self.compose_action(
                        id,
                        label.into(),
                        p,
                        ReviewAction::Replace(value),
                        cx,
                    ))
                };
            }
        }
        bar
    }
    fn compose_summary(&self, plan: &Composition, p: &picker::Picker, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let req = plan.request();
        let page = p.composition_page;
        let files = plan.files().len();
        let warnings = plan.warnings().len();
        let count = warnings + files + plan.details().len();
        let pages = count.div_ceil(LIMIT).max(1);
        let page = page.min(pages - 1);
        let start = page * LIMIT;
        let mut pager = div().flex().items_center().gap_2().text_sm().child(format!(
            "{} · {files}    {} · {}",
            lang.text("Файлов", "Files"),
            lang.text("Правок ссылок", "Link edits"),
            plan.details().len()
        ));
        if let Some(count) = plan.heading_bookmark_count() {
            pager = pager.child(format!(
                "{} · {count}",
                lang.text("Изменится закладок", "Bookmarks to update")
            ));
        }
        if pages > 1 {
            pager = pager.child(format!("{} / {pages}", page + 1));
            for (id, label, next) in [
                (
                    "compose-prev",
                    lang.text("Назад", "Previous"),
                    page.checked_sub(1),
                ),
                (
                    "compose-next",
                    lang.text("Далее", "Next"),
                    (page + 1 < pages).then_some(page + 1),
                ),
            ] {
                if let Some(next) = next {
                    let version = p.cancel.clone();
                    pager = pager.child(
                        div()
                            .id(id)
                            .cursor_pointer()
                            .text_color(self.accent())
                            .child(label)
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.picker
                                    && Arc::ptr_eq(&version, &p.cancel)
                                {
                                    p.composition_page = next;
                                    cx.notify();
                                }
                            })),
                    );
                }
            }
        }
        let mut rows = div()
            .id(("compose-changes", page))
            .overflow_y_scroll()
            .max_h(px(205.))
            .p_2()
            .bg(self.selected())
            .rounded_md();
        let alerts = plan.warnings().iter().skip(start).take(LIMIT);
        let available = LIMIT - alerts.len();
        for alert in alerts {
            rows = rows.child(
                div()
                    .text_sm()
                    .text_color(self.accent())
                    .child(alert.clone()),
            );
        }
        let paths = plan
            .files()
            .enumerate()
            .skip(start.saturating_sub(warnings))
            .take(available);
        let rest = available - paths.len();
        for (index, path) in paths {
            let role = if path == req.to && req.heading.is_none() {
                lang.text("Назначение", "Destination")
            } else if path == req.from {
                lang.text("Источник", "Source")
            } else {
                lang.text("Ссылки", "Links")
            };
            rows = rows.child(self.compose_action(
                ("compose-file", index),
                format!("{} · {role} · {path}", lang.text("Сравнить", "Compare")),
                p,
                ReviewAction::Open(index),
                cx,
            ));
        }
        for detail in plan
            .details()
            .iter()
            .skip(start.saturating_sub(warnings + files))
            .take(rest)
        {
            rows = rows.child(div().text_sm().child(detail.clone()))
        }
        if let Some((row, title)) = &req.heading {
            let previous = match &p.mode {
                picker::Mode::Compose(original) => {
                    original.heading.as_ref().map(|(_, old)| old.as_str())
                }
                _ => None,
            };
            rows = rows.child(div().mt_2().text_color(self.accent()).child(format!(
                "{} {} · {} → {}",
                lang.text("Строка", "Line"),
                row + 1,
                previous.unwrap_or_default(),
                title
            )));
            return div().flex().flex_col().min_h_0().child(pager).child(rows);
        }
        let tail = req.mode == PlacementMode::Append;
        let result = plan.preview();
        let preview = if tail {
            &result[result.char_indices().rev().nth(499).map_or(0, |(i, _)| i)..]
        } else {
            &result[..result
                .char_indices()
                .nth(500)
                .map_or(result.len(), |(i, _)| i)]
        };
        rows = rows
            .child(div().mt_2().text_color(self.accent()).child(if tail {
                lang.text("Конец результата", "End of result")
            } else {
                lang.text("Начало результата", "Start of result")
            }))
            .child(preview.to_owned());
        div().flex().flex_col().min_h_0().child(pager).child(rows)
    }

    fn compose_versions(
        &self,
        plan: &Composition,
        p: &picker::Picker,
        index: usize,
        page: usize,
        cx: &Context<Self>,
    ) -> Div {
        let Some(pair) = plan.change(index) else {
            return div();
        };
        self.review_versions(pair, index, page, |id, label, action| {
            self.compose_action(id, label, p, action, cx)
        })
    }

    pub(crate) fn review_versions(
        &self,
        (path, before, after): (&str, Option<&str>, Option<&str>),
        index: usize,
        page: usize,
        button: impl Fn(&'static str, String, ReviewAction) -> Stateful<Div>,
    ) -> Div {
        let lang = self.appearance.language;
        let mut bar = div().flex().gap_2().items_center().text_sm().child(button(
            "summary",
            lang.text("Все изменения", "All changes").into(),
            ReviewAction::Summary,
        ));
        let pages = before
            .unwrap_or_default()
            .len()
            .max(after.unwrap_or_default().len())
            .div_ceil(PART)
            .max(1);
        let page = page.min(pages - 1);
        bar = bar
            .flex_wrap()
            .child(button(
                "compose-changes",
                lang.text("По правкам", "By change").into(),
                ReviewAction::Open(index),
            ))
            .child(format!("{} / {pages}", page + 1));
        for (id, label, next) in [
            ("head", lang.text("Первая", "First"), 0),
            (
                "prev",
                lang.text("Назад", "Previous"),
                page.saturating_sub(1),
            ),
            (
                "next",
                lang.text("Далее", "Next"),
                (page + 1).min(pages - 1),
            ),
            ("tail", lang.text("Последняя", "Last"), pages - 1),
        ] {
            if next != page {
                bar = bar.child(button(id, label.into(), ReviewAction::Part(index, next)));
            }
        }
        let mut columns = div().flex().gap_2().min_h_0();
        for (id, label, text) in [
            ("before", lang.text("До", "Before"), before),
            ("after", lang.text("После", "After"), after),
        ] {
            columns = columns.child(
                div()
                    .id((id, page))
                    .flex_1()
                    .min_w_0()
                    .max_h(px(205.))
                    .overflow_y_scroll()
                    .bg(self.selected())
                    .p_2()
                    .text_sm()
                    .child(div().text_color(self.accent()).child(label))
                    .child(excerpt(lang, text, page)),
            );
        }
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .child(path.to_owned())
            .child(bar)
            .child(columns)
    }
}
