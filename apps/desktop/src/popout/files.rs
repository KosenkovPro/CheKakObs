use super::*;
mod actions;
pub(crate) use self::transfer::{TreeDelivery, transfer_menu};
pub(crate) use actions::Drag as ExplorerDrag;
mod transfer;

pub(crate) fn files_dragging(w: &Window, cx: &App) -> bool {
    tabs::active::<actions::Drag>(w, cx)
}
use gpui_component::WindowExt as _;
use serde_json::{Value, json};
use std::{collections::BTreeSet, rc::Rc};

#[derive(Default)]
pub(super) struct Explorer {
    pub(super) visible: bool,
    pub(super) overrides: crate::tree_controls::Overrides,
    folds: BTreeSet<String>,
    source: std::sync::Weak<Vault>,
    order: vault::TreeOrder,
    show_other_files: bool,
    rows: Option<Rc<Vec<String>>>,
    request: Option<Arc<()>>,
    dates: Option<Arc<vault::TreeDates>>,
    date_watch: Option<gpui::Task<()>>,
    generation: u64,
    motion: drag_scroll::Motion,
    scroll: UniformListScrollHandle,
    selection: tree_selection::Selection,
    selection_version: u64,
    pending_tree: Option<vault::TreePosition>,
    message: Option<&'static str>,
    cursor: Option<String>,
    prefix: tree_selection::TypeAhead,
    follow: Option<String>,
    reveal: Option<String>,
}

fn current(d: &Desk, h: AnyWindowHandle) -> Option<String> {
    d.window_blanks
        .get(&h.window_id())
        .and_then(|b| b.iter().position(|v| *v))
        .map_or_else(
            || d.window_tab(h).map(|t| t.n.path.clone()),
            |i| d.linked_tab(h, i).map(|l| l.path(d).to_owned()),
        )
}

impl Explorer {
    pub(super) fn snapshot_tree(&self, d: &Desk) -> Option<vault::TreePosition> {
        tree_selection::layout::snapshot(
            &self.pending_tree,
            self.rows.as_ref().map_or(&[], |rows| rows.as_slice()),
            &self.scroll,
            &self.selection,
            &self.cursor,
            d,
        )
    }
    pub(super) fn snapshot_folds(&self) -> Vec<String> {
        use vault::WindowSearch;
        let mut bytes = 0;
        self.folds
            .iter()
            .filter(|p| WindowSearch::valid_fold(p))
            .take(WindowSearch::MAX_FOLDS)
            .take_while(|p| {
                bytes += p.len();
                bytes <= WindowSearch::MAX_FOLD_BYTES
            })
            .cloned()
            .collect()
    }
    pub(super) fn new(saved: Option<&vault::WindowSearch>) -> Self {
        Self {
            visible: saved.is_some_and(|s| s.files_visible),
            overrides: saved
                .map(|s| (s.file_order, s.follow_file))
                .unwrap_or_default(),
            pending_tree: saved.and_then(|s| s.tree_position.clone()),
            folds: saved
                .into_iter()
                .flat_map(|s| s.file_folds.iter().cloned())
                .collect(),
            ..Default::default()
        }
    }
    fn invalidate(&mut self) {
        self.rows = None;
        self.dates = None;
        self.date_watch = None;
        self.request = None;
        self.generation += 1;
    }
    // A detached explorer can expose files hidden by the main window's folds.
    // Keep its old rows usable while rebuilding the date order off the UI thread.
    fn watch_dates(&mut self, cx: &mut Context<Popout>) {
        if self.date_watch.is_some() {
            return;
        }
        let Some(mut baseline) = self.dates.clone() else {
            return;
        };
        let source = self.source.clone();
        let folds = Arc::new(self.folds.clone());
        let order = self.order;
        let show_other_files = self.show_other_files;
        self.date_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(4))
                    .await;
                let Some(vault) = source.upgrade() else { break };
                let old = baseline.clone();
                let dirs = folds.clone();
                let changed = cx
                    .background_executor()
                    .spawn(async move {
                        if !old.changed(&vault) {
                            return None;
                        }
                        let (rows, dates) =
                            vault.explorer_with_dates(&dirs, order, show_other_files, || false);
                        dates.map(|dates| (rows, Arc::new(dates)))
                    })
                    .await;
                let Some((rows, dates)) = changed else {
                    continue;
                };
                let applied = this.update(cx, |p, cx| {
                    let Some(owner) = p.desk.upgrade() else {
                        return false;
                    };
                    let f = &mut p.files;
                    if !f.visible
                        || !f.fresh(owner.read(cx))
                        || !f.dates.as_ref().is_some_and(|d| Arc::ptr_eq(d, &baseline))
                    {
                        return false;
                    }
                    if cx.has_active_drag() {
                        return true;
                    }
                    if f.rows.as_deref() != Some(&rows) {
                        f.rows = Some(Rc::new(rows));
                        f.generation += 1;
                        cx.notify();
                    }
                    f.dates = Some(dates.clone());
                    baseline = dates;
                    true
                });
                if !matches!(applied, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn effective_order(&self, d: &Desk) -> vault::TreeOrder {
        self.overrides.0.unwrap_or_else(|| d.explorer_order())
    }
    fn follows(&self, d: &Desk) -> bool {
        self.overrides.1.unwrap_or_else(|| d.explorer_follows())
    }
    fn fresh(&self, d: &Desk) -> bool {
        d.workspace.files_enabled
            && self.source.ptr_eq(&Arc::downgrade(&d.v))
            && self.order == self.effective_order(d)
            && self.show_other_files == d.workspace.show_other_files
    }
    fn reveal_path(&mut self, d: &Desk, path: String) {
        let count = self.folds.len();
        if d.v
            .expand_explorer_path(&path, &mut self.folds, d.workspace.show_other_files)
            .is_ok()
        {
            if count != self.folds.len() {
                self.invalidate();
            }
            self.reveal = Some(path);
        }
    }
}

impl Popout {
    pub(crate) fn window_explorer_overrides(&self) -> crate::tree_controls::Overrides {
        self.files.overrides
    }

    pub(crate) fn change_window_explorer(
        &mut self,
        action: crate::tree_controls::ExplorerChange,
        cx: &mut Context<Self>,
    ) {
        use crate::tree_controls::ExplorerChange::*;
        let f = &mut self.files;
        match action {
            Sort(order) => f.overrides.0 = Some(order),
            Follow(enabled) => f.overrides.1 = Some(enabled),
            Inherit => f.overrides = (None, None),
        }
        if !matches!(action, Sort(_)) {
            f.follow = None;
        }
        cx.notify();
    }

    pub(crate) fn reveal_bookmark(
        &mut self,
        path: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        self.check_file_input(w, cx)?;
        let parent = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = parent.read(cx);
        if !self.marks || !d.workspace.files_enabled || !d.has_window(w.window_handle()) {
            return Err("Show bookmarks and enable the file explorer first");
        }
        let f = &mut self.files;
        let before = f.folds.len();
        d.v.expand_explorer_path(path, &mut f.folds, d.workspace.show_other_files)
            .map_err(|_| "Bookmark path unavailable")?;
        if before != f.folds.len() {
            f.invalidate();
        }
        f.pending_tree = None;
        f.selection = Default::default();
        f.selection_version += 1;
        f.message = None;
        f.reveal = Some(path.to_owned());
        self.show_files(w, cx);
        Ok(())
    }

    pub(super) fn show_files(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.search.input.read(cx).is_composing() {
            return;
        }
        if self.search.visible {
            self.hide_search(w, cx);
        }
        self.marks = false;
        self.files.visible = true;
        self.file_focus.focus(w, cx);
        self.last_left = Some("files");
        cx.notify();
    }
    pub(super) fn hide_files(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.file_focus.is_focused(w) {
            self.close_palette(w, cx);
        }
        self.files.visible = false;
        self.last_left = Some("files");
        cx.notify();
    }

    pub(super) fn sync_files(
        &mut self,
        parent: &Entity<Desk>,
        h: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let d = parent.read(cx);
        let f = &mut self.files;
        f.visible &= d.workspace.files_enabled;
        if !f.visible {
            f.date_watch = None;
            f.request = None;
            return;
        }
        if !f.fresh(d) {
            f.invalidate();
            f.source = Arc::downgrade(&d.v);
            f.order = f.effective_order(d);
            f.show_other_files = d.workspace.show_other_files;
            if !f.show_other_files {
                f.selection.hide_other_files(&d.v);
                f.cursor.take_if(|p| d.v.is_other_file(p));
            }
            f.folds.retain(|p| d.v.all_folder_paths().contains(p));
            f.cursor
                .take_if(|path| !tree_selection::selectable(&d.v, path, &f.folds));
            f.follow = None;
        }
        if f.rows.is_none() && f.request.is_none() {
            f.selection.refresh(&d.v, &f.folds, false);
        }
        let active = current(d, h).filter(|_| f.follows(d));
        // Preserve an explicit reveal while opening or rebuilding the explorer.
        if f.pending_tree.is_some() || f.reveal.is_some() {
            f.follow = active.clone();
        }
        if active != f.follow && f.selection.files.is_empty() && !cx.has_active_drag() {
            f.follow = active.clone();
            if let Some(path) = active {
                f.reveal_path(d, path);
            }
        }
        if f.rows.is_none() && f.request.is_none() {
            if let Some(cache) = d.tree_cache.as_ref().filter(|c| {
                c.matches(&d.v, &f.folds)
                    && c.order == f.order
                    && c.show_other_files == f.show_other_files
            }) {
                f.rows = Some(cache.paths.clone());
                f.dates = cache.dates.clone();
            } else {
                let vault = d.v.clone();
                let folds = f.folds.clone();
                let order = f.order;
                let show_other_files = f.show_other_files;
                let signal = Arc::downgrade(f.request.insert(Arc::new(())));
                let cancel = signal.clone();
                let task = cx.background_executor().spawn(async move {
                    vault.explorer_with_dates(&folds, order, show_other_files, || {
                        cancel.strong_count() == 0
                    })
                });
                cx.spawn(async move |this, cx| {
                    let (rows, dates) = task.await;
                    let _ = this.update(cx, |p, cx| {
                        if signal.strong_count() > 0 {
                            p.files.request = None;
                            p.files.rows = Some(Rc::new(rows));
                            p.files.dates = dates.map(Arc::new);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
        if let Some(rows) = &f.rows
            && let Some(saved) = f.pending_tree.take()
        {
            tree_selection::layout::restore(
                saved,
                rows,
                &f.scroll,
                &mut f.selection,
                &mut f.cursor,
                tree_style::Style::new(d).row_height,
            );
            f.selection_version += 1;
        }
        if let Some(rows) = &f.rows
            && let Some(first) = f.selection.resolve_first_row(rows)
        {
            f.reveal = Some(first);
            f.selection_version += 1;
        }
        if let Some(rows) = &f.rows
            && let Some(path) = f.reveal.take()
            && let Some(i) = rows.iter().position(|p| *p == path)
        {
            f.cursor = Some(path);
            f.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
        f.watch_dates(cx);
    }

    pub(super) fn files_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &e.keystroke;
        let m = k.modifiers;
        if !self.files.visible || !self.file_focus.is_focused(w) {
            return false;
        }
        let key = k.key.as_str();
        if tree_selection::trash_key(key, m) {
            use tree_selection::TrashTarget;
            w.prevent_default();
            cx.stop_propagation();
            if e.is_held || cx.has_active_drag() {
                return true;
            }
            let Some(parent) = self.desk.upgrade() else {
                return true;
            };
            let d = parent.read(cx);
            let target = self
                .files
                .rows
                .as_ref()
                .filter(|_| self.files.fresh(d))
                .and_then(|rows| {
                    self.files
                        .selection
                        .trash_target(rows, self.files.cursor.as_deref())
                });
            let (op, path) = match target {
                Some(TrashTarget::Folder(path)) => ("requestFolderTrash", path),
                Some(TrashTarget::Group(path)) => ("requestTreeTrash", path),
                Some(TrashTarget::File(path)) if d.v.contains_note(path) => ("requestTrash", path),
                Some(TrashTarget::File(path)) => ("requestAttachmentTrash", path),
                None => {
                    self.files.message = Some(tree_selection::trash_hint(d.appearance.language));
                    cx.notify();
                    return true;
                }
            };
            let args = json!({"path":path});
            self.explorer_click(op, &args, w, cx);
            return true;
        }
        if key == "enter" && m.alt && !m.control && !m.platform && !m.shift {
            let Some(desk) = self.desk.upgrade() else {
                return false;
            };
            let Some(path) = self
                .files
                .cursor
                .clone()
                .or_else(|| current(desk.read(cx), w.window_handle()))
                .filter(|p| {
                    self.files
                        .rows
                        .as_ref()
                        .is_some_and(|rows| rows.contains(p))
                })
            else {
                return false;
            };
            w.prevent_default();
            cx.stop_propagation();
            if !e.is_held {
                self.explorer_click("revealSystem", &json!({"path":path}), w, cx);
            }
            return true;
        }
        let primary = tree_selection::primary(m);
        if key == "enter" && primary {
            let Some(desk) = self.desk.upgrade() else {
                return false;
            };
            let d = desk.read(cx);
            let Some(path) = self
                .files
                .cursor
                .clone()
                .or_else(|| current(d, w.window_handle()))
                .filter(|p| {
                    self.files
                        .rows
                        .as_ref()
                        .is_some_and(|rows| rows.contains(p))
                })
            else {
                return false;
            };
            let Some(op) = tree_selection::open_key(d, &path, m) else {
                return false;
            };
            let ready =
                !e.is_held && !cx.has_active_drag() && !d.jump_busy(cx) && !d.mcp_dialog_open();
            w.prevent_default();
            cx.stop_propagation();
            if ready {
                if op == "openDuplicate" {
                    let _ = self.file_action("open", Some(&path), true, w, cx);
                } else {
                    self.explorer_click(op, &json!({"path":path}), w, cx);
                }
            }
            return true;
        }
        if m.alt || ((m.control || m.platform) && !primary) {
            return false;
        }
        if primary && !tree_selection::vertical_key(key) {
            let Some(op) = tree_selection::selection_key(e) else {
                return false;
            };
            w.prevent_default();
            cx.stop_propagation();
            if e.is_held {
                return true;
            }
            let cursor = self
                .files
                .cursor
                .clone()
                .or_else(|| {
                    self.desk
                        .upgrade()
                        .and_then(|d| current(d.read(cx), w.window_handle()))
                })
                .filter(|path| {
                    self.files
                        .rows
                        .as_ref()
                        .is_some_and(|rows| rows.contains(path))
                })
                .or_else(|| self.files.rows.as_ref()?.first().cloned());
            match op {
                "selectAll" => {
                    let _ = self.file_action("selectAll", None, false, w, cx);
                }
                "toggle" | "addRange" => {
                    if op == "addRange"
                        && let Some(path) = &cursor
                    {
                        self.files.selection.set_anchor_if_missing(path.clone());
                    }
                    let _ = self.file_action(op, cursor.as_deref(), false, w, cx);
                }
                _ => {
                    let mut a = if self.files.selection.files.is_empty() {
                        json!({"path":cursor})
                    } else {
                        json!({"selection":true})
                    };
                    a["format"] = json!(op);
                    self.explorer_click("copy", &a, w, cx);
                }
            }
            return true;
        }
        if let Some(query) = self.files.prefix.typed(e) {
            w.prevent_default();
            cx.stop_propagation();
            let _ = self.navigate_files(tree_selection::Navigation::typed(&query), false, w, cx);
            return true;
        }
        if !matches!(
            key,
            "escape"
                | "pageup"
                | "pagedown"
                | "home"
                | "end"
                | "up"
                | "down"
                | "left"
                | "right"
                | "enter"
                | "space"
                | "f2"
                | "insert"
        ) {
            return false;
        }
        cx.stop_propagation();
        w.prevent_default();
        if key == "escape" {
            if !e.is_held {
                if self.files.selection.files.is_empty() {
                    self.close_palette(w, cx);
                } else {
                    let _ = self.file_action("clear", None, false, w, cx);
                }
            }
            return true;
        }
        let Some(rows) = self.files.rows.as_ref().filter(|r| !r.is_empty()) else {
            return true;
        };
        if key == "enter"
            && !m.shift
            && let Some(path) = self
                .files
                .selection
                .group_target(rows, self.files.cursor.as_deref())
        {
            if !e.is_held {
                let args = json!({"operation":"openSelection","path":path});
                let result = self.send_window_tree(&args, &mut tab_search::Views::default(), w, cx);
                self.files.message = None;
                if result.is_err()
                    && let Some(desk) = self.desk.upgrade()
                {
                    self.files.message = Some(desk.read(cx).appearance.language.text(
                        "Не удалось открыть группу. Выберите заметки, не занятые в другом окне",
                        "Could not open the group. Select notes not in another window",
                    ));
                }
                cx.notify();
            }
            return true;
        }
        if let Some(nav) = tree_selection::Navigation::keyboard(key, m.shift, primary) {
            let _ = self.navigate_files(nav, e.is_held, w, cx);
            return true;
        }
        if key == "f2" {
            if e.is_held || cx.has_active_drag() {
                return true;
            }
            let Some(parent) = self.desk.upgrade() else {
                return true;
            };
            let d = parent.read(cx);
            let active = current(d, w.window_handle());
            let cursor = self.files.cursor.as_deref().or(active.as_deref());
            if self.files.fresh(d)
                && let Some(path) = self.files.selection.rename_target(rows, cursor)
            {
                let args = json!({"path":path});
                self.explorer_click("rename", &args, w, cx);
            } else {
                self.files.message = Some(tree_selection::rename_hint(d.appearance.language));
                cx.notify();
            }
            return true;
        }
        let at = self
            .files
            .cursor
            .clone()
            .or_else(|| {
                self.desk
                    .upgrade()
                    .and_then(|d| current(d.read(cx), w.window_handle()))
            })
            .and_then(|path| rows.iter().position(|r| *r == path));
        let i = at.unwrap_or(0);
        let path = &rows[i];
        let folder = path.ends_with('/');
        let folded = self.files.folds.contains(path);
        match key {
            "insert" => {
                let parent = path.rfind('/').map_or("/", |i| &path[..=i]);
                let a = json!({"path":parent,"kind":if m.shift{"folder"}else{"note"}});
                if !e.is_held {
                    self.explorer_click("create", &a, w, cx);
                }
                true
            }
            "space" if !folder => {
                let path = path.clone();
                if !e.is_held {
                    let _ = self.file_action("toggle", Some(&path), false, w, cx);
                }
                true
            }
            _ => {
                let op = if !folder {
                    "open"
                } else if folded {
                    "expand"
                } else {
                    "collapse"
                };
                let path = path.clone();
                if !e.is_held {
                    let _ = self.file_action(op, Some(&path), false, w, cx);
                }
                true
            }
        }
    }

    fn navigate_files(
        &mut self,
        nav: tree_selection::Navigation<'_>,
        held: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        self.check_file_input(w, cx)?;
        let parent = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = parent.read(cx);
        let f = &mut self.files;
        let h = w.window_handle();
        if !f.visible || !f.fresh(d) || !d.has_window(h) {
            return Err("Refresh the window explorer");
        }
        let rows = f.rows.as_ref().ok_or("Explorer pending")?;
        let page = tree_selection::page_step(&f.scroll, tree_style::Style::new(d).row_height);
        let active = current(d, h);
        let Some(step) = nav.resolve(
            rows,
            &f.folds,
            f.cursor.as_deref().or(active.as_deref()),
            page,
            held,
        ) else {
            return Ok(());
        };
        if let Some(anchor) = step.anchor {
            f.selection.set_anchor_if_missing(anchor);
        }
        self.file_action(step.op, Some(&step.target), false, w, cx)
    }

    fn check_file_input(&self, w: &mut Window, cx: &mut Context<Self>) -> Result<(), &'static str> {
        let dialog = w.has_active_dialog(cx);
        let h = w.window_handle();
        let parent = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = parent.read(cx);
        if d.jump_busy(cx)
            || d.mcp_dialog_open()
            || cx.has_active_drag()
            || self.search.input.read(cx).is_composing()
            || self.palette.is_some()
            || self.blank.input.read(cx).is_composing()
            || dialog
            || d.window_slides.contains_key(&h.window_id())
            || self.blank.quick.is_some()
            || self.link_choice.is_some()
            || self.picture.is_some()
            || self.field_sheet.is_some()
        {
            return Err("Finish window input first");
        }
        Ok(())
    }

    fn file_action(
        &mut self,
        op: &str,
        path: Option<&str>,
        duplicate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let h = w.window_handle();
        let parent = self.desk.upgrade().ok_or("Workspace closed")?;
        self.check_file_input(w, cx)?;
        let d = parent.read(cx);
        let f = &mut self.files;
        if !f.visible || !f.fresh(d) || !d.has_window(h) {
            return Err("Refresh the window explorer");
        }
        let rows = f.rows.as_ref().ok_or("Explorer pending")?;
        f.message = None;
        if let (Some(action), Some(p)) = (tree_selection::FolderAction::parse(op), path) {
            let before = f.folds.len();
            let selection = tree_selection::Selection::in_folder(
                &d.v,
                p,
                &mut f.folds,
                rows,
                action,
                f.show_other_files,
            )?;
            f.cursor = selection.anchor.clone();
            f.reveal = f.cursor.clone();
            f.selection = selection;
            f.selection_version += 1;
            if f.folds.len() != before {
                f.invalidate();
            }
            self.file_focus.focus(w, cx);
            cx.notify();
            return Ok(());
        }
        match (op, path) {
            ("collapseAll" | "expandAll", None) => {
                f.cursor = None;
                f.selection = Default::default();
                f.folds.clear();
                if op == "collapseAll" {
                    f.folds.clone_from(d.v.all_folder_paths());
                }
                f.invalidate();
            }
            ("revealActive", None) | ("reveal", Some(_)) => {
                let target = path
                    .map(str::to_owned)
                    .or_else(|| current(d, h))
                    .ok_or("No active file")?;
                if !tree_selection::selectable(&d.v, &target, &Default::default())
                    || (d.v.is_other_file(&target) && !f.show_other_files)
                {
                    return Err("Path is not indexed");
                }
                f.selection = Default::default();
                f.selection_version += 1;
                f.reveal_path(d, target);
            }
            ("clear", None) => {
                f.selection = Default::default();
                f.selection_version += 1;
            }
            ("selectAll", None) => {
                f.selection.all_files(rows, &d.v, &f.folds);
                f.selection_version += 1;
                self.file_focus.focus(w, cx);
            }
            ("focus" | "moveCursor" | "select" | "toggle" | "range" | "addRange", Some(p)) => {
                let i = rows
                    .iter()
                    .position(|v| v == p)
                    .ok_or("Choose a visible file or folder")?;
                let range = matches!(op, "range" | "addRange");
                if range && f.selection.anchor.is_none() {
                    return Err("Set a range anchor first");
                }
                if matches!(op, "focus" | "select") {
                    f.selection = Default::default();
                    f.selection.set_anchor_if_missing(p.to_owned());
                }
                if op == "moveCursor" {
                    f.selection
                        .set_anchor_if_missing(f.cursor.clone().unwrap_or_else(|| p.to_owned()));
                } else if op != "focus" {
                    f.selection.select_rows(
                        rows,
                        &d.v,
                        &f.folds,
                        p,
                        Modifiers {
                            control: op != "range",
                            shift: range,
                            ..Default::default()
                        },
                    );
                }
                f.selection_version += 1;
                f.cursor = Some(p.to_owned());
                f.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                self.file_focus.focus(w, cx);
            }
            ("collapseBranch" | "expandBranch", Some(p))
                if p.ends_with('/') && rows.iter().any(|r| r == p) =>
            {
                for dir in
                    d.v.all_folder_paths()
                        .range(p.to_owned()..)
                        .take_while(|dir| dir.starts_with(p))
                {
                    if op == "collapseBranch" {
                        f.folds.insert(dir.clone());
                    } else {
                        f.folds.remove(dir);
                    }
                }
                f.cursor = Some(p.to_owned());
                self.file_focus.focus(w, cx);
                f.invalidate();
            }
            ("collapse" | "expand", Some(p)) if p.ends_with('/') && rows.iter().any(|r| r == p) => {
                if (op == "collapse") == f.folds.contains(p) {
                    return Err("Folder already in requested state");
                }
                f.cursor = Some(p.to_owned());
                f.selection
                    .select_rows(rows, &d.v, &f.folds, p, Modifiers::default());
                self.file_focus.focus(w, cx);
                if !f.folds.remove(p) {
                    f.folds.insert(p.to_owned());
                }
                f.invalidate();
            }
            ("open", Some(p)) if d.v.is_other_file(p) && rows.iter().any(|r| r == p) => {
                let vault = d.v.clone();
                crate::tree_menu::reveal_system(&vault, p, cx)?;
            }
            ("open", Some(p)) if !p.ends_with('/') && rows.iter().any(|r| r == p) => {
                f.selection
                    .select_rows(rows, &d.v, &f.folds, p, Modifiers::default());
                f.selection_version += 1;
                f.cursor = Some(p.to_owned());
                let path = p.to_owned();
                let owner = self.owner;
                let source = f.source.clone();
                let view = cx.weak_entity();
                let snapshot = Rc::downgrade(rows);
                cx.defer(move |cx| {
                    let _ = owner.update(cx, |_, main, cx| {
                        let valid = view
                            .read_with(cx, |p, _| {
                                p.files.visible
                                    && p.files
                                        .rows
                                        .as_ref()
                                        .is_some_and(|r| snapshot.ptr_eq(&Rc::downgrade(r)))
                            })
                            .unwrap_or(false);
                        if !valid {
                            return;
                        }
                        parent.update(cx, |d, cx| {
                            if !source.ptr_eq(&Arc::downgrade(&d.v))
                                || !d.workspace.files_enabled
                                || !d.has_window(h)
                                || d.jump_busy(cx)
                                || d.mcp_dialog_open()
                            {
                                return;
                            }
                            let result = if d.v.contains_note(&path) {
                                search::open_result(
                                    d, h, path, None, None, duplicate, true, main, cx,
                                )
                            } else if duplicate {
                                d.open_document_tab(&path, main, cx)
                            } else {
                                d.open_quick_file(&path, true, main, cx)
                            };
                            let _ = view.update(cx, |p, cx| {
                                p.format_error = result.err();
                                cx.notify();
                            });
                            cx.notify();
                        });
                    });
                });
            }
            _ => return Err("Unsupported window explorer operation or stale path"),
        }
        cx.notify();
        Ok(())
    }

    pub(crate) fn selected_canvas_files(
        &self,
        anchor: &str,
        canvas: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Vec<String>, &'static str> {
        self.check_file_input(w, cx)?;
        let parent = self.desk.upgrade().ok_or("Workspace closed")?;
        let rows = self
            .files
            .rows
            .as_ref()
            .filter(|_| self.files.visible && self.files.fresh(parent.read(cx)))
            .ok_or("Refresh the window explorer")?;
        tree_selection::selected_canvas_files(rows, &self.files.selection.files, anchor, canvas)
    }

    pub(crate) fn window_tree(
        &mut self,
        delivery: &mut Option<TreeDelivery>,
        name: &str,
        a: &Value,
        views: &mut tab_search::Views,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let parent = self.desk.upgrade().ok_or("Workspace closed")?;
        let h = w.window_handle();
        self.sync_files(&parent, h, cx);
        let d = parent.read(cx);
        if !d.workspace.files_enabled || !d.has_window(h) {
            return Err("Window explorer unavailable");
        }
        let f = &self.files;
        let active = current(d, h);
        let order = f.effective_order(d);
        let visible = f.visible;
        let pending = visible && f.rows.is_none();
        let can_move_group = visible
            && f.fresh(d)
            && f.rows
                .as_ref()
                .is_some_and(|rows| f.selection.can_move_group(d, rows, &f.folds));
        let can_open_selection =
            visible && !pending && d.can_open_tree_selection(&f.selection.files, h, self.owner);
        let layout = crate::tree_style::Style::new(d);
        let page_rows = tree_selection::page_step(&f.scroll, layout.row_height);
        let scroll = f.scroll.0.borrow().base_handle.clone();
        let viewport = tree_selection::viewport_range(
            &f.scroll,
            layout.row_height,
            f.rows.as_ref().map_or(0, |rows| rows.len()),
        );
        let style = layout.describe();
        let token = mcp_session::digest_hex(
            &json!([
                a["view"],
                format!("{:?}", cx.entity_id()),
                f.generation,
                f.selection_version,
                d.workspace.composer,
                d.tree_editor_signature(),
                d.document_pane_signature(),
                d.workspace.search_enabled,
                d.workspace.bookmarks_enabled,
                d.tree_creation_kinds(),
                d.workspace.links.markdown,
                d.enabled(&Cmd::Quick),
                f.cursor,
                self.file_focus.is_focused(w),
                active,
                order,
                visible,
                pending,
                can_open_selection,
                d.can_move_tree(),
                can_move_group,
                style,
                viewport,
                f32::from(scroll.offset().y),
                f32::from(scroll.max_offset().y),
                page_rows,
                f.follows(d),
                f.overrides,
                d.explorer_overrides(),
                d.workspace.tree_order,
                d.workspace.follow_active_file,
                d.workspace.show_other_files
            ])
            .to_string(),
        );
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (name != "desktop_tree"
            || offset != 0
            || a.get("token").is_some()
            || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err("Refresh desktop_tree from offset zero");
        }
        if name == "desktop_tree" {
            let mut data = json!({"visible":visible,"pending":pending,"token":token,"order":order,"active":active,"createKinds":d.tree_creation_kinds(),"followActive":f.follows(d),"windowOrder":f.overrides.0,"windowFollowActive":f.overrides.1,"vaultOrder":d.workspace.tree_order.unwrap_or_default(),"vaultFollowActive":d.workspace.follow_active_file,"layoutOrder":d.sidebar.saved.file_order,"layoutFollowActive":d.sidebar.saved.follow_file,"showOtherFiles":d.workspace.show_other_files});
            data["cursor"] = json!(f.cursor);
            data["pageStep"] = json!(page_rows);
            data["style"] = style;
            data["canTrashFiles"] =
                json!(visible && !pending && d.can_trash_files(&f.selection.files));
            data["canTrashNotes"] =
                json!(visible && !pending && d.can_trash_notes(&f.selection.files));
            data["canOpenSelection"] = json!(can_open_selection);
            data["selectedCount"] = json!(f.selection.files.len());
            data["anchor"] = json!(f.selection.anchor);
            data["markdownLinks"] = json!(d.workspace.links.markdown);
            data["focused"] = json!(visible && self.file_focus.is_focused(w));
            if let Some(rows) = f.rows.as_ref().filter(|_| visible) {
                let total = rows.len();
                if offset > total {
                    return Err("Offset exceeds row count");
                }
                let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                let records =
                    rows.iter()
                        .enumerate()
                        .skip(offset)
                        .take(limit)
                        .map(|(index, path)| {
                            d.tree_record(
                                index,
                                path,
                                f.folds.contains(path),
                                &f.selection.files,
                                can_move_group,
                            )
                        });
                let (items, next) = mcp_session::record_page(a, offset, total, records)?;
                data["total"] = json!(total);
                data["items"] = json!(items);
                data["nextOffset"] = json!(next);
                data["viewportRange"] = json!(viewport);
                data["scrollY"] = json!(-f32::from(scroll.offset().y));
                data["maxScrollY"] = json!(f32::from(scroll.max_offset().y));
            }
            return Ok(data);
        }
        let op = if name == "desktop_tree_copy_preview" {
            "previewCopy"
        } else {
            a["operation"].as_str().ok_or("Missing operation")?
        };
        if a.get("copyToken").is_some() && !matches!(op, "copy" | "previewCopy") {
            return Err("copyToken requires a clipboard operation");
        }
        if op == "preview" {
            if !visible
                || !f.fresh(d)
                || !a.as_object().is_some_and(|obj| {
                    obj.keys()
                        .all(|k| matches!(k.as_str(), "token" | "operation" | "view" | "path"))
                })
            {
                return Err("Choose a visible file using path");
            }
            let rows = f.rows.as_ref().ok_or("Wait for explorer rows")?;
            let path = a["path"]
                .as_str()
                .filter(|p| rows.iter().any(|r| r == p))
                .ok_or("Row hidden or absent")?
                .to_owned();
            let origin = crate::preview::SearchSource::Explorer(
                Rc::downgrade(rows),
                Arc::downgrade(&d.v),
                Some(h),
            );
            self.check_file_input(w, cx)?;
            return parent.update(cx, |d, cx| {
                d.agent_search_preview(path, None, origin, w, cx)
            });
        }
        if matches!(op, "navigate" | "focusPanel" | "returnFocus") {
            if !a.as_object().is_some_and(|obj| {
                obj.keys().all(|k| {
                    matches!(k.as_str(), "view" | "operation" | "token")
                        || (op == "navigate"
                            && matches!(k.as_str(), "direction" | "mode" | "prefix"))
                })
            }) {
                return Err("Unexpected window explorer parameter");
            }
            if !visible || pending || !f.fresh(d) || !d.has_window(h) {
                return Err("Show the explorer and wait for its rows");
            }
            self.check_file_input(w, cx)?;
            match op {
                "navigate" => {
                    let nav = tree_selection::Navigation::command(a)?;
                    self.file_focus.focus(w, cx);
                    self.navigate_files(nav, false, w, cx)?;
                }
                "returnFocus" => {
                    if !self.file_focus.is_focused(w) {
                        return Err("Focus the explorer first");
                    }
                    self.close_palette(w, cx);
                }
                _ => self.file_focus.focus(w, cx),
            }
            cx.notify();
            return Ok(json!({"state":"dispatched"}));
        }
        if matches!(
            op,
            "requestTreeCopy"
                | "requestNoteTrash"
                | "requestTreeTrash"
                | "requestFolderTrash"
                | "openHistory"
        ) || crate::tree_menu::note_command(op).is_some()
            || crate::tree_menu::attachment_command(op).is_some()
        {
            if !a.as_object().is_some_and(|obj| {
                obj.keys()
                    .all(|k| matches!(k.as_str(), "view" | "operation" | "token" | "path"))
            }) {
                return Err("Unexpected window explorer parameter");
            }
            let path = a["path"].as_str().ok_or("Specify a visible note path")?;
            *delivery = Some(self.prepare_entry_action(path, op, w, cx)?);
            return Ok(Value::Null);
        }
        if matches!(op, "send" | "openSelection") {
            *delivery = Some(self.prepare_tree_delivery(a, views, w, cx)?);
            return Ok(Value::Null);
        }
        if a.get("targetView").is_some() {
            return Err("targetView requires send");
        }
        if matches!(
            op,
            "rename"
                | "moveToFolder"
                | "create"
                | "copy"
                | "previewCopy"
                | "bookmark"
                | "window"
                | "searchFolder"
                | "quickFolder"
                | "openRight"
                | "openDown"
                | "revealSystem"
                | "openExternal"
        ) {
            let fields: &[&str] = match op {
                "window" | "searchFolder" | "quickFolder" | "openRight" | "openDown"
                | "revealSystem" | "openExternal" | "moveToFolder" => &["path"],
                "rename" => &["path", "destination"],
                "create" => &["path", "kind"],
                "copy" => &["path", "selection", "format", "copyToken"],
                "previewCopy" => &["path", "selection", "format", "copyToken", "offset"],
                _ => &["path", "selection"],
            };
            if !a.as_object().is_some_and(|obj| {
                obj.keys().all(|k| {
                    matches!(k.as_str(), "token" | "operation" | "view")
                        || fields.contains(&k.as_str())
                })
            }) {
                return Err("Unexpected window explorer parameter");
            }
            if matches!(op, "rename" | "moveToFolder")
                && f.selection.files.len() > 1
                && (!can_move_group
                    || !a["path"]
                        .as_str()
                        .is_some_and(|p| f.selection.files.contains(p)))
            {
                return Err("Select a movable group including this row, or clear selection first");
            }
            return self.explorer_request(op, a, w, cx);
        }
        if op == "openDuplicate"
            && !a["path"]
                .as_str()
                .is_some_and(|p| d.can_open_document_tab(p))
        {
            return Err("Choose a note or media file to open in another tab");
        }
        if matches!(
            op,
            "show" | "sort" | "inheritExplorer" | "followActive" | "showOtherFiles" | "scroll"
        ) {
            self.check_file_input(w, cx)?;
        }
        for field in [
            "path",
            "format",
            "order",
            "selection",
            "kind",
            "enabled",
            "pixels",
            "destination",
        ] {
            let required = match op {
                "reveal" | "select" | "toggle" | "range" | "addRange" | "focus" | "moveCursor"
                | "collapseBranch" | "expandBranch" | "collapse" | "expand" | "open"
                | "openDuplicate" => field == "path",
                op if tree_selection::FolderAction::parse(op).is_some() => field == "path",
                "sort" => field == "order",
                "followActive" | "showOtherFiles" => field == "enabled",
                "scroll" => field == "pixels",
                _ => false,
            };
            if required != a.get(field).is_some() {
                return Err("Missing or unrelated window explorer parameter");
            }
        }
        match op {
            "show" if !visible => self.show_files(w, cx),
            "inheritExplorer" if visible => {
                self.change_window_explorer(crate::tree_controls::ExplorerChange::Inherit, cx);
            }
            "sort" if visible => {
                let order = serde_json::from_value::<vault::TreeOrder>(a["order"].clone())
                    .map_err(|_| "Specify order")?;
                self.change_window_explorer(crate::tree_controls::ExplorerChange::Sort(order), cx);
            }
            "showOtherFiles" if visible => {
                let enabled = a["enabled"].as_bool().ok_or("Specify enabled")?;
                if !parent.update(cx, |d, cx| d.set_other_files(enabled, cx)) {
                    return Err("Could not save explorer preference");
                }
                cx.notify();
            }
            "followActive" if visible => {
                let enabled = a["enabled"].as_bool().ok_or("Specify enabled")?;
                self.change_window_explorer(
                    crate::tree_controls::ExplorerChange::Follow(enabled),
                    cx,
                );
            }
            "scroll" if visible && !pending => {
                let y = a["pixels"].as_u64().ok_or("Specify pixels")?;
                scroll.set_offset(point(px(0.), -px(y as f32).min(scroll.max_offset().y)));
                cx.notify();
            }
            op if tree_selection::FolderAction::parse(op).is_some() => {
                self.file_action(op, a["path"].as_str(), false, w, cx)?;
                return Ok(
                    json!({"state":"dispatched","selectedCount":self.files.selection.files.len()}),
                );
            }
            "openDuplicate" => self.file_action("open", a["path"].as_str(), true, w, cx)?,
            _ => self.file_action(op, a["path"].as_str(), false, w, cx)?,
        }
        Ok(json!({"state":"dispatched"}))
    }

    pub(super) fn files_view(&self, d: &Desk, h: AnyWindowHandle, cx: &Context<Self>) -> Div {
        let lang = d.appearance.language;
        let hover = d.chrome_hover();
        let style = crate::tree_style::Style::new(d);
        let vault = d.v.clone();
        let accent = d.accent();
        let current = current(d, h);
        let controls = d.explorer_controls(
            self.desk.clone(),
            Some((cx.weak_entity(), self.files.overrides)),
        );
        let mut bar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .justify_center()
            .children(
                [
                    ("note", lang.text("Новая заметка", "New note"), Icon::New),
                    (
                        "folder",
                        lang.text("Новая папка", "New folder"),
                        Icon::FolderPlus,
                    ),
                ]
                .into_iter()
                .map(|(kind, label, icon)| {
                    div()
                        .id(kind)
                        .role(Role::Button)
                        .aria_label(label)
                        .rounded_sm()
                        .px_2()
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .child(d.glyph(icon, 16.))
                        .hover(move |b| b.bg(hover))
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(label).build(w, cx)
                        })
                        .on_click(cx.listener(move |p, _, w, cx| {
                            p.explorer_click("create", &json!({"path":"/","kind":kind}), w, cx);
                        }))
                }),
            )
            .child(d.tree_sort_menu(controls.clone()))
            .child(d.follow_file_button(controls));
        for (i, (op, label, icon)) in [
            (
                "revealActive",
                lang.text("Показать активный файл", "Reveal active file"),
                Icon::LocateFile,
            ),
            (
                "collapseAll",
                lang.text("Свернуть все папки", "Collapse all folders"),
                Icon::FoldFolders,
            ),
            (
                "expandAll",
                lang.text("Развернуть все папки", "Expand all folders"),
                Icon::UnfoldFolders,
            ),
            (
                "hide",
                lang.text("Скрыть панель", "Hide sidebar"),
                Icon::Close,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            bar = bar.child(
                div()
                    .id(("window-tree-action", i))
                    .role(Role::Button)
                    .aria_label(label)
                    .rounded_sm()
                    .px_2()
                    .cursor_pointer()
                    .hover(move |b| b.bg(hover))
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .child(d.glyph(icon, 16.))
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                    .on_click(cx.listener(move |p, _, w, cx| {
                        if op == "hide" {
                            p.hide_files(w, cx)
                        } else {
                            let _ = p.file_action(op, None, false, w, cx);
                        }
                    })),
            );
        }
        let scroll = self.files.scroll.0.borrow().base_handle.clone();
        let motion = self.files.motion.clone();
        let panel = div()
            .capture_any_mouse_up(tabs::explorer_outside)
            .on_mouse_up_out(MouseButton::Left, tabs::explorer_outside)
            .on_drag_move::<actions::Drag>(move |event, w, _| {
                if event.bounds.contains(&event.event.position) {
                    motion.start(&scroll, drag_scroll::Axis::Tree, w);
                }
            })
            .track_focus(&self.file_focus)
            .tab_index(0)
            .flex()
            .flex_col()
            .bg(d.panel())
            .min_h_0()
            .px_2()
            .child(bar)
            .child(
                div()
                    .id("window-tree-root")
                    .flex_none()
                    .px_1()
                    .py_1()
                    .text_xs()
                    .child(if self.files.selection.files.is_empty() {
                        lang.text("Корень хранилища", "Vault root").to_owned()
                    } else {
                        format!(
                            "{} {}",
                            lang.text("Корень · Выбрано", "Root · Selected"),
                            self.files.selection.files.len()
                        )
                    })
                    .drag_over::<actions::Drag>(move |b, _, _, _| b.bg(accent.opacity(0.25)))
                    .on_drop(cx.listener(|_, drag: &actions::Drag, w, cx| {
                        drag.drop_at("/".into(), w, cx)
                    })),
            );
        let panel = panel.when_some(self.files.message, |panel, msg| {
            panel.child(div().text_xs().p_1().child(msg))
        });
        let Some(rows) = self.files.rows.clone() else {
            return panel.child(lang.text("Загрузка…", "Loading…"));
        };
        if rows.is_empty() {
            return panel.child(lang.text("Нет файлов", "No files"));
        }
        panel.child(
            uniform_list(
                "window-file-list",
                rows.len(),
                cx.processor(move |p, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|index| {
                            let path = rows.get(index)?.clone();
                            let folder = path.ends_with('/');
                            let collapsed = p.files.folds.contains(&path);
                            let tip = path.clone();
                            let source = Arc::downgrade(&vault);
                            let preview = p.desk.upgrade().and_then(|desk| {
                                let d = desk.read(cx);
                                (d.workspace.page_preview && d.previewable_file(&path))
                                    .then_some(d.workspace.preview_ctrl)
                            });
                            let origin = crate::preview::SearchSource::Explorer(
                                Rc::downgrade(&rows),
                                source.clone(),
                                Some(h),
                            );
                            let preview_path = path.clone();
                            let preview_rows = Rc::downgrade(&rows);
                            let snapshot = Rc::downgrade(&rows);
                            let drag = actions::Drag::new(p, &path, &rows, cx);
                            let desk = p.desk.clone();
                            let owner = p.owner;
                            let menu = drag.clone();
                            let dest = path.clone();
                            Some(
                                style
                                    .row(
                                        div().id(("window-file", index)),
                                        &path,
                                        vault.contains_note(&path),
                                        collapsed,
                                        p.files.selection.files.is_empty()
                                            && current.as_ref() == Some(&path),
                                        p.files.selection.files.contains(&path),
                                        p.files.cursor.as_ref() == Some(&path),
                                    )
                                    .cursor_pointer()
                                    .when(preview != Some(false), |el| {
                                        el.tooltip(move |w, cx| {
                                            if preview.is_some()
                                                && crate::hotkeys::primary(w.modifiers())
                                            {
                                                return cx.new(|_| tree_style::EmptyTip).into();
                                            }
                                            tree_style::entry_tip(&source, &tip, lang, w, cx)
                                        })
                                    })
                                    .when(preview.is_some(), |el| {
                                        el.on_mouse_move(cx.listener(move |p, e, _, cx| {
                                            if p.files.visible
                                                && p.files.rows.as_ref().is_some_and(|items| {
                                                    preview_rows.ptr_eq(&Rc::downgrade(items))
                                                })
                                            {
                                                let _ = p.desk.update(cx, |d, cx| {
                                                    d.search_preview(
                                                        &preview_path,
                                                        None,
                                                        origin.clone(),
                                                        e,
                                                        cx,
                                                    )
                                                });
                                            }
                                        }))
                                    })
                                    .on_drag(drag, move |drag, _, w, cx| {
                                        tabs::begin_drag(drag, desk.clone(), owner, w, cx)
                                    })
                                    .when(folder, |b| {
                                        b.drag_over::<actions::Drag>(move |b, _, _, _| {
                                            b.bg(accent.opacity(0.25))
                                        })
                                        .on_drop(
                                            cx.listener(move |_, drag: &actions::Drag, w, cx| {
                                                drag.drop_at(dest.clone(), w, cx)
                                            }),
                                        )
                                    })
                                    .on_click(cx.listener(move |p, e: &ClickEvent, w, cx| {
                                        if !p
                                            .files
                                            .rows
                                            .as_ref()
                                            .is_some_and(|r| snapshot.ptr_eq(&Rc::downgrade(r)))
                                        {
                                            return;
                                        }
                                        let op = if !folder {
                                            "open"
                                        } else if collapsed {
                                            "expand"
                                        } else {
                                            "collapse"
                                        };
                                        let m = e.modifiers();
                                        let toggle = m.control || m.platform || m.alt;
                                        let op = if m.shift && p.files.selection.anchor.is_some() {
                                            if toggle { "addRange" } else { "range" }
                                        } else if toggle {
                                            "toggle"
                                        } else if m.shift {
                                            "select"
                                        } else {
                                            op
                                        };
                                        let _ = p.file_action(op, Some(&path), false, w, cx);
                                    }))
                                    .context_menu(move |m, w, cx| menu.menu(m, w, cx)),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.files.scroll)
            .flex_1()
            .min_h_0(),
        )
    }
}
