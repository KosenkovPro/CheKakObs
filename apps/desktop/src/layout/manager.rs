use super::*;
mod import;
mod inspectors;
mod keys;
mod mcp;
mod navigation_history;
mod note_states;
mod pending;
mod placements;
mod playback;
pub(crate) use playback::PlaybackReview;
mod preview;
mod searches;
mod strips;
mod trees;
pub(super) use strips::{StripOrder, main_file_ranks, restore_file_focus};

#[derive(Clone)]
enum LoadDisplay {
    Saved,
    Current,
    Selected(serde_json::Value),
}

impl LoadDisplay {
    fn target<'a>(
        &self,
        screens: &'a [crate::placement::Screen],
    ) -> Option<&'a crate::placement::Screen> {
        match self {
            Self::Saved => None,
            Self::Current => placements::current(screens),
            Self::Selected(key) => screens
                .iter()
                .find(|s| s.allowed && s.uuid.is_some() && s.fingerprint() == *key),
        }
    }
}

pub(crate) struct Manager {
    pub name: Entity<InputState>,
    filter: Entity<InputState>,
    cursor: Option<usize>,
    pub(super) search_focus: bool,
    editing: Option<Edit>,
    replacement: Option<PlaybackReview>,
    message: String,
    expanded: Option<String>,
    list: ScrollHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Import,
    Rename,
    Copy,
    Replace,
    Delete,
}

#[derive(serde::Serialize)]
struct Batch {
    // Destination -> (original workspace name, skipped tabs).
    sources: std::collections::BTreeMap<String, (String, usize)>,
    first: String,
    rest: Vec<(String, Layout)>,
}

struct Edit {
    batch: Option<Batch>,
    imported: Option<import::Counts>,
    source: String,
    before: Layout,
    changes: Vec<preview::Change>,
    proposed: Option<Vec<preview::Pane<String>>>,
    op: Operation,
    draft: String,
    return_to_filter: bool,
    review: ScrollHandle,
}

impl Edit {
    fn needs_name(&self) -> bool {
        self.batch.is_none() && self.op.needs_name()
    }

    fn imports<'a>(&'a self, input: &'a str) -> impl Iterator<Item = (&'a str, &'a Layout)> {
        let first = self.batch.as_ref().map_or(input, |b| b.first.as_str());
        std::iter::once((first, &self.before)).chain(
            self.batch
                .iter()
                .flat_map(|b| b.rest.iter().map(|(name, data)| (name.as_str(), data))),
        )
    }
}

impl Operation {
    fn needs_name(self) -> bool {
        matches!(self, Self::Rename | Self::Copy | Self::Import)
    }
    fn label(self, lang: vault::UiLanguage) -> &'static str {
        match self {
            Self::Import => lang.text("Импортировать", "Import"),
            Self::Rename => lang.text("Переименовать", "Rename"),
            Self::Copy => lang.text("Создать копию", "Make a copy"),
            Self::Replace => lang.text("Заменить", "Replace"),
            Self::Delete => lang.text("Удалить", "Delete"),
        }
    }
}

fn summary(data: &Layout, lang: vault::UiLanguage) -> String {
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
        + data.file_window_slots().count()
        + data.media_windows.len()
        + data.graph_windows.len();
    let mut line = format!(
        "{} {} · {} {} · {} {windows}",
        lang.text("Заметок", "Notes"),
        data.tabs.len(),
        lang.text("Групп", "Groups"),
        groups,
        lang.text("Отдельных окон", "Separate windows"),
    );
    if !data.pages.is_empty() {
        line.push_str(&format!(
            " · {} {}",
            lang.text("Веб и видео", "Web and video"),
            data.pages.len()
        ));
    }
    let vault_count = searches::count(data);
    if vault_count > 0 {
        line.push_str(&format!(
            " · {} {vault_count}",
            lang.text("Поиск по хранилищу", "Vault searches")
        ));
    }
    let searches = data.group_reading_searches.len() + data.window_reading_searches.len();
    if searches > 0 {
        line.push_str(&format!(
            " · {} {searches}",
            lang.text("Панелей поиска в заметках", "In-note searches")
        ));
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
        line.push_str(&format!(
            " · {} {linked}",
            lang.text("Связанных видов", "Linked views")
        ));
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
    pub(crate) fn launch_workspace_edit(
        &mut self,
        edit: vault::launch::WorkspaceEdit,
        vault_name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        use vault::launch::WorkspaceEdit;
        let lang = self.appearance.language;
        let busy = lang.text(
            "Завершите текущее действие",
            "Finish the current operation first",
        );
        if !self.workspace.workspaces || !self.enabled(&Cmd::Layouts) {
            return Err(lang
                .text("Раскладки недоступны", "Workspaces unavailable")
                .into());
        }
        if self.manager.is_some()
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || self.deleting.is_some()
            || cx.has_active_drag()
        {
            return Err(busy.into());
        }

        // Review the live layout. A matching name is never a request to
        // overwrite immediately, even when the caller supplied the name.
        let (name, operation) = match edit {
            WorkspaceEdit::Delete(name) => {
                if !self.layouts.named.contains_key(&name) {
                    return Err(lang
                        .text("Раскладка не найдена", "Workspace not found")
                        .into());
                }
                (name, Some(Operation::Delete))
            }
            WorkspaceEdit::Save(Some(name)) if self.layouts.named.contains_key(&name) => {
                self.layout_ready()?;
                (name, Some(Operation::Replace))
            }
            WorkspaceEdit::Save(Some(name)) => {
                (self.layouts.available_name_in(&name, None, lang)?, None)
            }
            WorkspaceEdit::Save(None) => (String::new(), None),
        };
        self.show_manager(w, cx);
        if let Some(op) = operation {
            self.edit_named(&name, op, w, cx);
        } else if let Some(m) = &self.manager {
            m.name.update(cx, |input, cx| input.set_value(name, w, cx));
        }
        let m = self.manager.as_mut().ok_or(busy)?;
        m.message = format!("ckobs · {} · {vault_name}", lang.text("Хранилище", "Vault"));
        cx.notify();
        Ok(())
    }

    pub(crate) fn show_manager(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let lang = self.appearance.language;
        if !self.workspace.workspaces || !self.guard_property_input(cx) || self.manager.is_some() {
            return;
        }
        if self.v.name().is_none() {
            self.status = lang
                .text("Сначала откройте папку", "Open a folder first")
                .into();
            return;
        }
        let name = cx.new(|cx| {
            InputState::new(w, cx).placeholder(lang.text("Название раскладки", "Workspace name"))
        });
        let filter = cx.new(|cx| {
            InputState::new(w, cx).placeholder(if cfg!(target_os = "macos") {
                lang.text(
                    "Название, путь или поисковый запрос · ⌘F",
                    "Name, path or search query · ⌘F",
                )
            } else {
                lang.text(
                    "Название, путь или поисковый запрос · Ctrl+F",
                    "Name, path or search query · Ctrl+F",
                )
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
            replacement: None,
            message: String::new(),
            expanded: None,
            list: ScrollHandle::new(),
            search_focus: self.q.read(cx).focus_handle(cx).is_focused(w),
        });
        name.update(cx, |q, cx| q.focus(w, cx));
        cx.notify();
    }

    fn review_workspace_import(
        &mut self,
        text: &str,
        include_pages: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        let mut previews =
            self.v
                .preview_workspace_destinations(text, &self.workspace, lang, include_pages)?;
        let mut counts = import::Counts::default();
        for (_, plan) in &mut previews {
            self.import_panels(plan);
            counts.include(plan);
        }
        let mut plans = previews.into_iter();
        let m = self
            .manager
            .as_mut()
            .filter(|m| m.editing.is_none() && !m.composing(cx) && self.workspace.workspaces)
            .ok_or(lang.text(
                "Завершите действие в окне раскладок",
                "Finish the current workspace action",
            ))?;
        let (source, plan) = plans
            .next()
            .ok_or(lang.text("Нет раскладок", "No workspaces"))?;
        let batch = if let Some(first) = source {
            let mut reserved = self.layouts.clone();
            let mut sources = std::collections::BTreeMap::new();
            let mut allocate = |name: &str| {
                let key = reserved
                    .available_name_in(name, None, lang)
                    .unwrap_or_else(|_| reserved.copy_name_in(name, lang));
                reserved.named.insert(key.clone(), Layout::default());
                key
            };
            let original = first;
            let first = allocate(&original);
            sources.insert(first.clone(), (original, plan.skipped));
            let mut rest = Vec::new();
            for (name, item) in plans {
                let original = name.ok_or(lang.text("Нет имени", "Missing name"))?;
                let key = allocate(&original);
                sources.insert(key.clone(), (original, item.skipped));
                rest.push((key, item.layout));
            }
            Some(Batch {
                first,
                rest,
                sources,
            })
        } else {
            None
        };
        let collection = batch.is_some();
        let draft = m.name.read(cx).value().to_string();
        let initial = if draft.trim().is_empty() {
            let name = lang.text("Из Obsidian", "From Obsidian");
            self.layouts
                .available_name_in(name, None, lang)
                .unwrap_or_else(|_| self.layouts.copy_name_in(name, lang))
        } else {
            draft.clone()
        };
        m.editing = Some(Edit {
            imported: Some(counts),
            batch,
            source: if collection {
                "workspaces.json"
            } else {
                "workspace.json"
            }
            .into(),
            before: plan.layout,
            op: Operation::Import,
            changes: Vec::new(),
            proposed: None,
            draft,
            return_to_filter: m.filter.read(cx).focus_handle(cx).is_focused(w),
            review: ScrollHandle::new(),
        });
        m.message.clear();
        if !collection {
            m.name.update(cx, |v, cx| {
                v.set_value(initial, w, cx);
                v.focus(w, cx);
            });
        }
        cx.notify();
        Ok(())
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
        let (changes, proposed, replacement) = if op == Operation::Replace {
            let (current, playback) = self.layout_for_review(w, cx);
            let changes = preview::changes(&before, &current, self.appearance.language);
            let proposed = changes
                .iter()
                .any(|c| matches!(c, preview::Change::Divider { .. }))
                .then(|| {
                    preview::panes_in(&current, self.appearance.language)
                        .into_iter()
                        .map(|p| preview::Pane {
                            group: p.group,
                            visual_group: p.visual_group,
                            rect: p.rect,
                            selected: p.selected.to_owned(),
                        })
                        .collect()
                });
            (changes, proposed, Some(playback))
        } else {
            (vec![], None, None)
        };
        let Some(m) = &mut self.manager else { return };
        m.replacement = replacement;
        m.editing = Some(Edit {
            imported: None,
            batch: None,
            source: source.into(),
            before,
            changes,
            proposed,
            op,
            draft,
            review: ScrollHandle::new(),
            return_to_filter: m.filter.read(cx).focus_handle(cx).is_focused(w),
        });
        m.message.clear();
        if op.needs_name() {
            let initial = if op == Operation::Copy {
                self.layouts.copy_name_in(source, self.appearance.language)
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
            m.replacement = None;
            m.message.clear();
            m.name.update(cx, |q, cx| {
                q.set_value(edit.draft, w, cx);
                if !edit.return_to_filter {
                    q.focus(w, cx);
                }
            });
            if edit.return_to_filter {
                m.focus_filter(false, w, cx);
            }
            cx.notify();
        }
    }

    fn prepare_named_layout(
        &mut self,
        replacing_windows: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        self.layout_ready()?;
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.deleting.is_some()
            || self.tabs.iter().any(|t| t.opening)
        {
            return Err(lang
                .text(
                    "Дождитесь загрузки вкладок и завершите операции с файлами",
                    "Wait for tabs to load and finish file operations",
                )
                .into());
        }
        if !self.guard_window_fields_for(replacing_windows, cx) {
            if replacing_windows {
                return Err(self.status.clone());
            }
            let message = lang.text(
                "Завершите правку перед сменой раскладки",
                "Finish editing before changing workspaces",
            );
            return Err(
                match self
                    .layout_pending(false, cx)
                    .iter()
                    .find(|r| r.blocked && r.kind != "note")
                {
                    Some(row) => format!("{message} · {} · {}", row.label, row.path),
                    None => message.into(),
                },
            );
        }
        if !self.sync(w, cx) {
            let message = lang.text("Не удалось сохранить заметки", "Could not save notes");
            if let Some(t) = self.tabs.iter().find(|t| t.conflict.is_some()) {
                return Err(format!(
                    "{message} · {} · {}",
                    t.n.path,
                    t.conflict.as_deref().unwrap_or_default()
                ));
            }
            return Err(format!(
                "{message} · {}",
                lang.text(
                    "Проверьте ввод и черновики",
                    "Check pending input and drafts"
                )
            ));
        }
        self.layout_ready()
    }

    fn save_named(
        &mut self,
        expected: Option<(&str, &PlaybackReview)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<String> {
        let lang = self.appearance.language;
        let m = self
            .manager
            .as_ref()
            .ok_or(lang.text("Окно закрыто", "Workspace manager closed"))?;
        let input = m.name.read(cx).value().to_string();
        let mut next = self.layouts.clone();
        let (key, message) = if let Some(edit) = &m.editing {
            let from = edit.source.as_str();
            if edit.op != Operation::Import && next.named.get(from) != Some(&edit.before) {
                return Err(lang
                    .text(
                        "Раскладка изменилась. Отмените действие и выберите её заново",
                        "Workspace changed. Cancel and select it again",
                    )
                    .into());
            }
            match edit.op {
                Operation::Import => {
                    let mut saved = Vec::new();
                    for (name, layout) in edit.imports(&input) {
                        let to = next.available_name_in(name, None, lang)?;
                        if layout.tabs.iter().any(|t| !self.v.contains_note(&t.path))
                            || layout
                                .boards
                                .iter()
                                .any(|t| !self.workspace.canvas || !self.v.is_board(&t.path))
                            || layout
                                .bases
                                .iter()
                                .any(|t| !self.workspace.bases || !self.v.is_base(&t.path))
                            || layout.pdfs.iter().any(|t| {
                                self.v.local_media(&t.path) != Some(vault::LocalMedia::Pdf)
                            })
                        {
                            return Err(lang
                                .text(
                                    "Состав документов изменился. Повторите импорт",
                                    "Available documents changed. Repeat the import",
                                )
                                .into());
                        }
                        next.named.insert(to.clone(), layout.clone());
                        saved.push(to);
                    }
                    self.commit_layouts(next)?;
                    if saved.len() > 1 {
                        return Ok(format!(
                            "{} · {}",
                            lang.text("Импортировано раскладок", "Imported workspaces"),
                            saved.len()
                        ));
                    }
                    let to = &saved[0];
                    return Ok(format!(
                        "{} «{to}»",
                        lang.text("Импортирована раскладка", "Imported workspace")
                    ));
                }
                Operation::Rename | Operation::Copy => {
                    let rename = edit.op == Operation::Rename;
                    let to = next.available_name_in(&input, rename.then_some(from), lang)?;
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
                        if lang == vault::UiLanguage::En {
                            format!("Workspace renamed to “{to}”")
                        } else {
                            format!("Раскладка переименована в «{to}»")
                        }
                    } else {
                        if lang == vault::UiLanguage::En {
                            format!("Created copy “{to}”")
                        } else {
                            format!("Создана копия «{to}»")
                        }
                    });
                }
                Operation::Delete => {
                    next.named.remove(from);
                    next.shortcuts.remove(from);
                    let removed = next.command_ids.remove(from);
                    let message = if lang == vault::UiLanguage::En {
                        format!("Deleted workspace “{from}”")
                    } else {
                        format!("Раскладка «{from}» удалена")
                    };
                    self.commit_layouts(next)?;
                    if let Some(id) = removed {
                        let mut p = self.workspace.clone();
                        p.pinned_commands.retain(|other| other != &id);
                        p.recent_commands.retain(|other| other != &id);
                        if p != self.workspace {
                            if self.v.save_workspace(&self.workspace, &p).is_err() {
                                return Ok(format!(
                                    "{message}. {}",
                                    lang.text(
                                        "Не удалось обновить настройки палитры",
                                        "Could not update command palette settings"
                                    )
                                ));
                            }
                            self.workspace = p;
                        }
                    }
                    return Ok(message);
                }
                Operation::Replace => (
                    from.to_owned(),
                    if lang == vault::UiLanguage::En {
                        format!("Updated workspace “{from}”")
                    } else {
                        format!("Раскладка «{from}» обновлена")
                    },
                ),
            }
        } else {
            let key = next.available_name_in(&input, None, lang)?;
            let message = if lang == vault::UiLanguage::En {
                format!("Saved workspace “{key}”")
            } else {
                format!("Раскладка «{key}» сохранена")
            };
            (key, message)
        };
        self.prepare_named_layout(false, w, cx)?;
        if self.layouts != next {
            return Err(lang
                .text(
                    "Список раскладок изменился. Повторите действие",
                    "Workspace list changed. Try again",
                )
                .into());
        }
        let snapshot = self.reviewed_layout(w, cx, expected.map(|(_, review)| review));
        if let Some((id, _)) = expected
            && mcp::snapshot_id(&snapshot)? != id
        {
            return Err(mcp::STALE.into());
        }
        if let Some(edit) = self.manager.as_ref().and_then(|m| m.editing.as_ref())
            && edit.op == Operation::Replace
            && edit.changes != preview::changes(&edit.before, &snapshot, self.appearance.language)
        {
            return Err(self
                .appearance
                .language
                .text(
                    "Раскладка изменилась. Отмените замену и проверьте её заново",
                    "The workspace changed. Cancel replacement and review it again",
                )
                .into());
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
        display: LoadDisplay,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<(usize, usize)> {
        let lang = self.appearance.language;
        if !self.can_switch_layout(name) || self.picker.is_some() {
            return Err(lang
                .text(
                    "Раскладка недоступна. Проверьте список и завершите открытые действия",
                    "Workspace unavailable. Check the list and finish pending actions",
                )
                .into());
        }
        if !self.guard_main_close(w, cx) {
            return Err(self.status.clone());
        }
        if self.jump_busy(cx) {
            return Err(lang
                .text(
                    "Завершите ввод перед сменой раскладки",
                    "Finish typing before switching workspaces",
                )
                .into());
        }
        let display_error = lang.text(
            "Параметры экрана изменились. Выберите экран заново",
            "Display changed. Choose a display again",
        );
        let target = if matches!(display, LoadDisplay::Saved) {
            None
        } else {
            Some(
                display
                    .target(&placements::screens(w, cx))
                    .ok_or(display_error)?
                    .fingerprint(),
            )
        };
        let mut data = self.layouts.named[name].clone();
        self.prepare_named_layout(true, w, cx)?;
        if self.layouts.named.get(name) != Some(&data) {
            return Err(lang
                .text(
                    "Раскладка изменилась. Выберите её заново",
                    "Workspace changed. Select it again",
                )
                .into());
        }
        if let Some(key) = target {
            let screens = placements::screens(w, cx);
            let screen = display.target(&screens).ok_or(display_error)?;
            if key != screen.fingerprint() {
                return Err(display_error.into());
            }
            if matches!(display, LoadDisplay::Current) {
                placements::follow_parent(&mut data);
            } else {
                placements::on_display(&mut data, screen);
            }
        }
        let incomplete = trees::rows(&data)
            .filter(|tree| tree.unavailable(self).next().is_some())
            .count();
        let _parked = self.pin_parked_notes(cx)?;
        self.manager = None;
        let missing = self.restore_layout_windows(data, w, cx);
        if incomplete > 0 {
            let warning = format!(
                "{} · {incomplete}",
                lang.text(
                    "Окна с недоступными элементами выделения в дереве файлов",
                    "Windows with unavailable file explorer selections",
                )
            );
            if missing > 0 {
                self.status.push_str(&format!(" · {warning}"));
            } else {
                self.status = warning;
            }
        }
        if let Ok(id) = self.layout_command_id(name) {
            self.remember_id(&id);
        }
        Ok((missing, incomplete))
    }

    fn load_named(
        &mut self,
        name: &str,
        display: LoadDisplay,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .manager
            .as_ref()
            .is_some_and(|m| m.editing.is_some() || m.composing(cx))
        {
            return;
        }
        if let Err(message) = self.switch_layout(name, display, w, cx) {
            if let Some(m) = &mut self.manager {
                m.message = message;
            } else {
                self.status = message;
            }
        }
        cx.notify();
    }

    pub(crate) fn manage(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        if let Cmd::LoadLayout(name) = &cmd {
            self.load_named(name, LoadDisplay::Saved, w, cx);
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
                let _ = self.submit_layout(None, w, cx);
            }
            _ => return,
        }
        cx.notify();
    }

    fn submit_layout(
        &mut self,
        expected: Option<(&str, &PlaybackReview)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<String> {
        let result = self.save_named(expected, w, cx);
        if let Some(m) = &mut self.manager {
            m.message = match &result {
                Ok(msg) | Err(msg) => msg.clone(),
            };
            if result.is_ok() {
                m.replacement = None;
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

    fn layout_details(&self, data: &Layout, screens: &[crate::placement::Screen]) -> Div {
        let lang = self.appearance.language;
        let mut details = div().flex().flex_col().gap_1().text_sm();
        let mut paths = Vec::new();
        details = details
            .child(preview::Panels::from_layout(data).caption(self.appearance.language))
            .child(preview::ribbon_caption(
                data.ribbon.as_ref(),
                self.appearance.language,
            ));
        for position in placements::rows(data) {
            details = details.child(position.view(screens, self));
        }
        for find in preview::reading_finds(data) {
            details = details.child(find.caption(self.appearance.language));
        }
        let panes = preview::panes_in(data, self.appearance.language);
        if !panes.is_empty() {
            details = details.child(self.layout_map(&panes, false));
            for divider in grid::saved_dividers(data) {
                details =
                    details.child(preview::divider_caption(&divider, self.appearance.language));
            }
        }
        let docs = self.layout_documents(data);
        if !data.pages.is_empty() {
            let actions = docs
                .iter()
                .filter_map(|d| d.page.map(|(_, entry)| entry.action));
            let reuse = actions
                .clone()
                .filter(|a| matches!(a, web::RestorePage::Reuse(_)))
                .count();
            let suspend = actions.filter(|a| *a == web::RestorePage::Suspend).count();
            let skip = data.pages.len() - reuse - suspend;
            let lang = self.appearance.language;
            details = details.child(format!(
                "{} {reuse} · {} {suspend} · {} {skip}",
                lang.text("Открыты", "Open"),
                lang.text("Без загрузки", "Suspended"),
                lang.text("Будут пропущены", "Skipped")
            ));
        }
        let disabled = docs
            .iter()
            .filter(|doc| doc.indexed && doc.module_disabled(self))
            .count()
            + if self.workspace.graph {
                0
            } else {
                preview::graphs(data)
                    .filter(|g| self.graph_indexed(g))
                    .count()
            };
        if disabled > 0 {
            details = details.child(div().text_color(self.accent()).child(format!(
                "{} · {disabled}",
                lang.text(
                    "Документы и графы с отключённым модулем",
                    "Indexed documents and graphs with a disabled module"
                )
            )));
        }
        let missing = docs.iter().filter(|doc| !doc.indexed).count()
            + preview::graphs(data)
                .filter(|g| !self.graph_indexed(g))
                .count();
        if missing > 0 {
            details = details.child(
                div()
                    .text_color(rgb(if self.appearance.light {
                        0xb32d39
                    } else {
                        0xef8991
                    }))
                    .child(format!(
                        "{}{missing}. {}",
                        lang.text("Нет в индексе · ", "Not indexed · "),
                        lang.text(
                            "Проверьте пути перед открытием.",
                            "Check paths before opening."
                        )
                    )),
            );
        }
        for tree in trees::rows(data) {
            let caption = tree.preview(self);
            if tree.unavailable(self).next().is_some() {
                details = details.child(div().text_color(self.accent()).child(caption));
            } else {
                paths.push(caption);
            }
        }
        let slots = strips::slots(data);
        let listed = slots
            .iter()
            .filter_map(|s| s.note_path())
            .collect::<std::collections::BTreeSet<_>>();
        let linked = preview::linked_panels(data, self.appearance.language);
        for anchor in strips::anchors(data) {
            paths.push(anchor.caption(self.appearance.language));
        }
        for slot in strips::forecast(self, &slots, &docs) {
            paths.push(slot.caption(self.appearance.language));
        }
        for doc in docs {
            if doc.kind == "note"
                && doc.indexed
                && listed.contains(doc.path)
                && !linked.contains_key(doc.path)
            {
                continue;
            }
            let mut label = doc.detail;
            if !doc.indexed {
                label.insert_str(0, lang.text("Нет в индексе · ", "Not indexed · "))
            }
            if doc.detached {
                label.push_str(lang.text(" · отдельное окно", " · separate window"))
            }
            if data.split.is_some() && !doc.groups.is_empty() {
                let names = doc
                    .groups
                    .iter()
                    .map(|&group| {
                        panes
                            .iter()
                            .find(|p| p.group == group)
                            .map_or(group, |p| p.visual_group)
                            .to_string()
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                label.push_str(&format!(
                    " · {} {names}",
                    if doc.groups.len() == 1 {
                        lang.text("группа", "group")
                    } else {
                        lang.text("группы", "groups")
                    }
                ));
            }
            paths.push(format!("{label} · {}", doc.path));
        }
        let choices = self.graph_fallbacks(data);
        for graph in preview::graphs(data) {
            let mut line = graph.detail(self.appearance.language);
            if !self.graph_indexed(&graph) {
                line.insert_str(0, lang.text("Нет в индексе · ", "Not indexed · "));
            }
            if !self.workspace.graph {
                line.insert_str(
                    0,
                    lang.text("Модуль графа отключён · ", "Graph disabled · "),
                );
            }
            if let Some(tab) = graph.fallback(&choices) {
                line.push_str(&format!(
                    " · {} №{tab}",
                    lang.text("Возможная замена графа", "Likely graph fallback")
                ));
            }
            paths.push(line);
        }
        paths.extend(searches::rows(data).map(|search| search.caption(lang)));
        if paths.is_empty() {
            details = details.child(lang.text("Нет открытых документов", "No open documents"));
        }
        paths.extend(
            navigation_history::stacks(data)
                .iter()
                .map(|stack| stack.caption(lang)),
        );
        paths.extend(
            note_states::rows(data)
                .into_iter()
                .filter(|row| row.has_structure())
                .map(|row| row.caption(lang)),
        );
        paths.extend(
            inspectors::rows(data, lang)
                .iter()
                .map(|row| row.caption(lang)),
        );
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

    fn named_rows(
        &self,
        m: &Manager,
        screens: &[crate::placement::Screen],
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let lang = self.appearance.language;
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
                    .child(lang.text("Сохранённых раскладок пока нет", "No saved workspaces yet")),
            );
        }
        let q = m.query(cx);
        let mut rank = 0;
        for (i, (name, data)) in self.layouts.named.iter().enumerate() {
            if !preview::matches(name, data, &q) {
                continue;
            }
            let position = rank;
            let selected = m.cursor == Some(position);
            rank += 1;
            let expanded = m.expanded.as_ref() == Some(name);
            let source = name.clone();
            let title = div()
                .id(("layout-details", i))
                .when(selected, |d| d.bg(hover))
                .aria_label(format!("{} · {name}", lang.text("Подробности", "Details")))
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
                        Some(keys) => format!(
                            "{} · {}",
                            summary(data, lang),
                            crate::hotkeys::display_keys(keys)
                        ),
                        None => summary(data, lang),
                    },
                ))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if let Some(m) = &mut s.manager {
                        m.choose(position, (!expanded).then(|| source.clone()));
                        m.focus_filter(false, w, cx);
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
                            lang.text("Открыть", "Open").into(),
                            Cmd::LoadLayout(name.clone()),
                            cx,
                        )),
                );
            if expanded {
                let mut actions = div().flex().flex_wrap().gap_2().items_center().text_sm();
                actions = actions.child(div().text_xs().opacity(0.8).child(lang.text(
                    "Alt+D Копия · Alt+R Замена · Alt+Del Удаление",
                    "Alt+D Copy · Alt+R Replace · Alt+Del Delete",
                )));
                if let Some(screen) = placements::current(screens) {
                    let source = name.clone();
                    let label = format!(
                        "{} · {} · Alt+Enter",
                        if screen.compositor_placed {
                            lang.text("Подогнать под этот экран", "Fit to this display")
                        } else {
                            lang.text("Открыть на этом экране", "Open on this display")
                        },
                        screen.number
                    );
                    actions = actions.child(
                        div()
                            .id(("layout-open-here", i))
                            .role(Role::Button)
                            .aria_label(label.clone())
                            .cursor_pointer()
                            .rounded_sm()
                            .text_color(self.accent())
                            .p_1()
                            .hover(move |d| d.bg(hover))
                            .child(label)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.load_named(&source, LoadDisplay::Current, w, cx)
                            })),
                    );
                }
                for screen in screens
                    .iter()
                    .filter(|s| s.allowed && !s.current && s.uuid.is_some())
                {
                    let source = name.clone();
                    let key = screen.fingerprint();
                    let mut label = format!(
                        "{} {} · {:.0}×{:.0}",
                        if screen.compositor_placed {
                            lang.text("Подогнать окна под экран", "Fit windows to display")
                        } else {
                            lang.text("Отдельные окна на экран", "Detached windows on display")
                        },
                        screen.number,
                        f32::from(screen.work.size.width),
                        f32::from(screen.work.size.height)
                    );
                    if screen.number <= 9 {
                        label.push_str(&format!(" · Alt+{}", screen.number));
                    }
                    actions = actions.child(
                        div()
                            .id(("layout-open-screen", screen.number))
                            .role(Role::Button)
                            .aria_label(label.clone())
                            .cursor_pointer()
                            .rounded_sm()
                            .text_color(self.accent())
                            .p_1()
                            .hover(move |d| d.bg(hover))
                            .child(label)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.load_named(&source, LoadDisplay::Selected(key.clone()), w, cx)
                            })),
                    );
                }
                for (j, (op, label)) in [
                    (Operation::Rename, lang.text("Переименовать", "Rename")),
                    (Operation::Copy, lang.text("Создать копию", "Make a copy")),
                    (
                        Operation::Replace,
                        lang.text(
                            "Заменить текущей раскладкой",
                            "Replace with current workspace",
                        ),
                    ),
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
                    lang.text("Удалить", "Delete").into(),
                    Cmd::RemoveLayout(name.clone()),
                    cx,
                ));
                item = item
                    .child(actions)
                    .child(self.layout_details(data, screens));
            }
            rows = rows.child(item);
        }
        if rank == 0 && !self.layouts.named.is_empty() {
            rows = rows.child(
                div()
                    .py_2()
                    .text_sm()
                    .child(lang.text("Раскладки не найдены", "No matching workspaces")),
            )
        }
        rows
    }

    pub(crate) fn manager_view(
        &self,
        m: &Manager,
        w: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let screens = placements::screens(w, cx);
        let lang = self.appearance.language;
        let edit = m.editing.as_ref();
        let naming = edit.is_none_or(Edit::needs_name);
        let prompt = match edit {
            None => lang
                .text(
                    "Сохраните вкладки, окна, панели и поиск для этой папки.",
                    "Save tabs, windows, panels and search for this folder.",
                )
                .into(),
            Some(e) => match e.op {
                Operation::Import => {
                    let import::Counts {
                        tabs,
                        skipped,
                        windows,
                        docking_groups: docking,
                        graphs,
                        ignored_graph_fields,
                        web_pages,
                        media_tabs,
                        docked_pages,
                        panel_pins,
                        skipped_panels,
                        skipped_buttons,
                    } = e.imported.unwrap_or_default();
                    let source = &e.source;
                    let count = e.batch.as_ref().map_or(1, |b| 1 + b.rest.len());
                    let destinations = if web_pages + media_tabs == 0 {
                        String::new()
                    } else if lang == vault::UiLanguage::En {
                        format!(
                            " Saves {web_pages} full URLs and {media_tabs} media paths without loading. {docked_pages} tabs open in separate windows on explicit load."
                        )
                    } else {
                        format!(
                            " Сохранятся полные URL ({web_pages}) и пути к медиа ({media_tabs}) без загрузки. Вкладок с отдельным окном после ручной загрузки {docked_pages}."
                        )
                    };
                    if lang == vault::UiLanguage::En {
                        format!(
                            "From {source} · {count} workspaces · {tabs} tabs · {graphs} graphs · {panel_pins} panel pins · {ignored_graph_fields} ignored graph fields · {windows} separate windows · {docking} extra docking groups · Skipped {skipped} tabs, {skipped_panels} panel items and {skipped_buttons} ribbon items.{destinations}"
                        )
                    } else {
                        format!(
                            "Из {source} · Раскладок {count} · Вкладок {tabs} · Графов {graphs} · Закреплений панелей {panel_pins} · Пропущено полей графа {ignored_graph_fields} · Отдельных окон {windows} · Новых групп для возврата {docking} · Пропущено вкладок {skipped}, элементов панелей {skipped_panels}, кнопок ленты {skipped_buttons}.{destinations}"
                        )
                    }
                }
                Operation::Rename => {
                    if lang == vault::UiLanguage::En {
                        format!("New name for “{}”", e.source)
                    } else {
                        format!("Новое название для «{}»", e.source)
                    }
                }
                Operation::Copy => {
                    if lang == vault::UiLanguage::En {
                        format!("Copy of saved workspace “{}”", e.source)
                    } else {
                        format!("Копия сохранённой раскладки «{}»", e.source)
                    }
                }
                Operation::Replace if lang == vault::UiLanguage::En => format!(
                    "Replace “{}” with the current tabs and windows? This overwrites the saved workspace.",
                    e.source
                ),
                Operation::Replace => format!(
                    "Заменить «{}» текущим расположением вкладок и окон? Старая раскладка будет перезаписана.",
                    e.source
                ),
                Operation::Delete if lang == vault::UiLanguage::En => format!(
                    "Delete workspace “{}”? All documents will stay in their current locations.",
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
        if edit.is_none() {
            for include_pages in [false, true] {
                let hover = self.chrome_hover();
                let (label, help) = if include_pages {
                    (lang.text("Из буфера с URL и медиа…","Import with URLs and media…"),
                     lang.text("Также сохранить полные веб-адреса и пути к медиа из буфера обмена. При импорте они не загружаются.",
                     "Also save full web addresses and local media paths from the clipboard. Import does not load them."))
                } else {
                    (lang.text("Из буфера…", "Import clipboard…"),
                     lang.text("Предпросмотр workspace.json или workspaces.json без веб- и медиавкладок.",
                     "Preview workspace.json or workspaces.json without web and media tabs."))
                };
                form = form.child(
                    div()
                        .id(if include_pages {
                            "layout-import-pages"
                        } else {
                            "layout-import"
                        })
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label(label)
                        .cursor_pointer()
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .hover(move |d| d.bg(hover))
                        .child(label)
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(help).build(w, cx)
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let text = cx
                                .read_from_clipboard()
                                .and_then(|v| v.text())
                                .unwrap_or_default();
                            if let Err(message) =
                                s.review_workspace_import(&text, include_pages, w, cx)
                                && let Some(m) = s.manager.as_mut()
                            {
                                m.message = message;
                                cx.notify();
                            }
                        })),
                );
            }
        }
        if edit.is_some() {
            form = form.child(
                div()
                    .id("layout-edit-cancel")
                    .role(Role::Button)
                    .cursor_pointer()
                    .p_1()
                    .child(lang.text("Отмена", "Cancel"))
                    .on_click(cx.listener(|s, _, w, cx| s.cancel_named(w, cx))),
            );
        }
        if naming {
            form = form.child(
                self.btn(
                    94001,
                    edit.map_or(lang.text("Сохранить", "Save"), |e| {
                        e.op.label(lang)
                    })
                    .into(),
                    Cmd::SaveLayout,
                    cx,
                ),
            );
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
                    .child(format!(
                        "{} · {}",
                        op.label(lang),
                        if cfg!(target_os = "macos") {
                            "⌘↵"
                        } else {
                            "Ctrl+Enter"
                        }
                    ))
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
                    .child(
                        div()
                            .flex_1()
                            .text_lg()
                            .child(lang.text("Рабочие пространства", "Manage workspaces")),
                    )
                    .child(self.btn(
                        94000,
                        lang.text("Закрыть", "Close").into(),
                        Cmd::DismissLayouts,
                        cx,
                    )),
            )
            .child(prompt)
            .child(form);
        if (edit.is_none() || edit.is_some_and(|e| e.op == Operation::Replace))
            && let Some(line) = self.layout_pending_line(cx)
        {
            panel = panel.child(line);
        }
        if !m.message.is_empty() {
            panel = panel.child(div().text_color(self.accent()).child(m.message.clone()));
        }
        if let Some(edit) = edit {
            let mut review = div().flex().flex_col().gap_1();
            if edit.op == Operation::Replace {
                review = review.child(div().text_sm().child(if edit.changes.is_empty() {
                    self.appearance.language.text(
                        "В предпросмотре нет различий",
                        "No differences in the preview",
                    )
                } else {
                    self.appearance.language.text(
                        "Изменения в раскладке · файлы останутся на диске",
                        "Workspace changes · files will stay on disk",
                    )
                }));
                let lang = self.appearance.language;
                if let Some(panes) = &edit.proposed {
                    review = review.child(
                        div()
                            .text_xs()
                            .child(lang.text("После замены", "After replacement")),
                    );
                    review = if panes.is_empty() {
                        review.child(lang.text("Одна группа", "One group"))
                    } else {
                        review.child(self.layout_map(panes, true))
                    };
                }
                for (i, change) in edit.changes.iter().enumerate() {
                    let caption = change.caption(self.appearance.language);
                    review = review.child(
                        div()
                            .id(("layout-diff", i))
                            .when(
                                !matches!(
                                    change,
                                    preview::Change::Divider { .. }
                                        | preview::Change::Panels { .. }
                                        | preview::Change::Ribbon { .. }
                                        | preview::Change::ReadingFind { .. }
                                ),
                                |d| d.truncate(),
                            )
                            .text_sm()
                            .child(caption.clone())
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(caption.clone()).build(w, cx)
                            }),
                    );
                }
                review = review.child(
                    div()
                        .text_xs()
                        .pt_2()
                        .child(lang.text("Сохранённая раскладка", "Saved workspace")),
                );
            }
            if let Some(batch) = &edit.batch {
                for (name, layout) in edit.imports("") {
                    let mut heading = name.to_owned();
                    if let Some((original, skipped)) = batch.sources.get(name) {
                        if original != name {
                            heading = format!("{original} → {name}");
                        }
                        if *skipped > 0 {
                            heading.push_str(&format!(
                                " · {} {skipped}",
                                lang.text("Пропущено", "Skipped")
                            ));
                        }
                    }
                    review = review
                        .child(div().pt_2().text_color(self.accent()).child(heading))
                        .child(div().text_xs().child(summary(layout, lang)))
                        .child(self.layout_details(layout, &screens));
                }
            } else {
                panel = panel.child(div().text_xs().child(summary(&edit.before, lang)));
                review = review.child(self.layout_details(&edit.before, &screens));
            }
            panel = panel.child(
                div()
                    .id("layout-review")
                    .track_scroll(&edit.review)
                    .min_h_0()
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .child(review),
            );
        } else {
            panel = panel
                .child(Input::new(&m.filter))
                .child(div().text_xs().opacity(0.8).child(lang.text(
                    "↑↓ Выбор · PgUp/PgDn Страница · Alt+←/→ Подробности · F2 Переименовать",
                    "↑↓ Select · PgUp/PgDn Page · Alt+←/→ Details · F2 Rename",
                )))
                .child(self.named_rows(m, &screens, cx));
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
