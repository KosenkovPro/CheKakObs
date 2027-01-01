use super::*;
use std::collections::BTreeSet;
pub(crate) mod layout;
mod navigation;
pub(crate) use self::navigation::{Navigation, TypeAhead, open_key, primary, selection_key};

// Shared by the two virtualized explorers. Keep one row in common between pages.
pub(crate) fn page_step(scroll: &UniformListScrollHandle, row_height: f32) -> usize {
    let height = scroll.0.borrow().base_handle.bounds().size.height;
    ((f32::from(height) / row_height).floor() as usize)
        .saturating_sub(1)
        .max(1)
}

pub(crate) fn viewport_range(
    scroll: &UniformListScrollHandle,
    row_height: f32,
    count: usize,
) -> Option<[usize; 2]> {
    let scroll = scroll.0.borrow();
    let handle = &scroll.base_handle;
    let viewport = f32::from(handle.bounds().size.height);
    if viewport <= 0. || row_height <= 0. || count == 0 {
        return None;
    }
    let y = f32::from(-handle.offset().y);
    let start = (y / row_height).floor() as usize;
    let end = (((y + viewport) / row_height).ceil() as usize).min(count);
    (start < end).then(|| [start, end - 1])
}

pub(crate) fn vertical_key(key: &str) -> bool {
    matches!(key, "up" | "down" | "home" | "end" | "pageup" | "pagedown")
}

pub(crate) fn vertical_target(
    key: &str,
    position: Option<usize>,
    len: usize,
    step: usize,
) -> usize {
    let last = len.saturating_sub(1);
    let at = position.unwrap_or(0);
    match key {
        "home" => 0,
        "end" => last,
        "up" => at.saturating_sub(1),
        "down" => position.map_or(0, |i| i.saturating_add(1).min(last)),
        "pageup" => at.saturating_sub(step),
        "pagedown" => at.saturating_add(step).min(last),
        _ => at,
    }
}

/// Translate an explorer destination into the rename dialog's syntax.
/// Callers validate visibility against their own window's snapshot.
pub(crate) fn drop_destination<'a>(
    source: &str,
    group: bool,
    paths: impl IntoIterator<Item = &'a str>,
    folder: &str,
) -> Result<String, &'static str> {
    let folder = if folder == "/" { "" } else { folder };
    if paths
        .into_iter()
        .any(|p| p.ends_with('/') && folder.starts_with(p))
    {
        return Err("Cannot move a folder into itself");
    }
    if group {
        return Ok(if folder.is_empty() {
            "/".into()
        } else {
            folder.to_owned()
        });
    }
    let trimmed = source.trim_end_matches('/');
    let name = trimmed.rsplit('/').next().ok_or("Missing source name")?;
    let new = format!("{folder}{name}");
    if new == trimmed {
        return Err("Already in destination");
    }
    Ok(format!("./{new}"))
}

// Arc::make_mut dissociates weak references even when this is the last
// strong owner. A rescanned vault or an in-place index edit invalidates rows.
pub(super) struct Snapshot {
    pub source: std::sync::Weak<Vault>,
    pub dates: Option<Arc<vault::TreeDates>>,
    pub order: vault::TreeOrder,
    pub show_other_files: bool,
    pub collapsed: BTreeSet<String>,
    pub paths: std::rc::Rc<Vec<String>>,
}
impl Snapshot {
    pub fn matches(&self, v: &Arc<Vault>, folds: &BTreeSet<String>) -> bool {
        self.source.ptr_eq(&Arc::downgrade(v)) && self.collapsed == *folds
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FolderAction {
    pub op: &'static str,
    scope: vault::FolderScope,
    notes_only: bool,
}

impl FolderAction {
    pub const ALL: [Self; 4] = [
        Self {
            op: "selectFolderNotes",
            scope: vault::FolderScope::Children,
            notes_only: true,
        },
        Self {
            op: "selectFolderFiles",
            scope: vault::FolderScope::Children,
            notes_only: false,
        },
        Self {
            op: "selectBranchNotes",
            scope: vault::FolderScope::Subtree,
            notes_only: true,
        },
        Self {
            op: "selectBranchFiles",
            scope: vault::FolderScope::Subtree,
            notes_only: false,
        },
    ];

    pub fn parse(op: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.op == op)
    }

    pub fn title(self, lang: vault::UiLanguage) -> &'static str {
        use vault::FolderScope::*;
        match (self.scope, self.notes_only) {
            (Children, true) => lang.text("Выделить заметки в папке", "Select notes in folder"),
            (Children, false) => lang.text("Выделить файлы в папке", "Select files in folder"),
            (Subtree, true) => lang.text(
                "Выделить заметки с подпапками",
                "Select notes including subfolders",
            ),
            (Subtree, false) => lang.text(
                "Выделить файлы с подпапками",
                "Select files including subfolders",
            ),
        }
    }
}

#[derive(Default)]
pub(super) struct Selection {
    pub files: BTreeSet<String>,
    pub revealed_folder: Option<String>,
    pub(super) anchor: Option<String>,
    pending_first_row: bool,
}
pub(super) fn selectable(v: &Vault, path: &str, collapsed: &BTreeSet<String>) -> bool {
    if let Some(dir) = path.strip_suffix('/') {
        v.all_folder_paths().contains(path)
            && !dir
                .match_indices('/')
                .any(|(i, _)| collapsed.contains(&dir[..=i]))
    } else {
        v.visible_file(path, collapsed)
            || (v.is_other_file(path)
                && !path
                    .match_indices('/')
                    .any(|(i, _)| collapsed.contains(&path[..=i])))
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TrashTarget<'a> {
    Folder(&'a str),
    File(&'a str),
    Group(&'a str),
}

pub(crate) fn trash_hint(lang: vault::UiLanguage) -> &'static str {
    lang.text(
        "Выберите одну видимую папку или видимые файлы",
        "Select one visible folder or visible files",
    )
}

pub(crate) fn trash_key(key: &str, m: Modifiers) -> bool {
    !m.alt
        && !m.shift
        && !m.control
        && ((!m.platform && key == "delete")
            || (cfg!(target_os = "macos") && m.platform && key == "backspace"))
}

pub(crate) fn rename_hint(lang: vault::UiLanguage) -> &'static str {
    lang.text(
        "Выберите видимые файлы или папки для переименования или переноса",
        "Select visible files or folders to rename or move",
    )
}

impl Selection {
    pub(crate) fn can_move_group(
        &self,
        d: &Desk,
        rows: &[String],
        collapsed: &BTreeSet<String>,
    ) -> bool {
        self.files.len() > 1
            && d.can_move_tree()
            && self.files.iter().all(|path| {
                (d.v.contains_note(path) || d.v.movable_entry(path))
                    && selectable(&d.v, path, collapsed)
            })
            && rows.iter().filter(|p| self.files.contains(*p)).count() == self.files.len()
    }

    // A keyboard move follows the selection even when the cursor was moved
    // independently. The first selected row is in display order, not path order.
    pub(crate) fn rename_target<'a>(
        &self,
        rows: &'a [String],
        cursor: Option<&str>,
    ) -> Option<&'a str> {
        if self.files.is_empty() {
            let path = cursor?;
            return rows.iter().find(|r| *r == path).map(String::as_str);
        }
        let mut selected = rows.iter().filter(|r| self.files.contains(*r));
        let first = selected.next()?;
        let mut target = first;
        let mut visible = 1;
        for row in selected {
            if Some(row.as_str()) == cursor {
                target = row;
            }
            visible += 1;
        }
        (visible == self.files.len()).then_some(target.as_str())
    }

    // A missing cursor must never silently become the first row after a refresh.
    // Use the entire selection or decline, even if only one member disappeared.
    pub(crate) fn trash_target<'a>(
        &self,
        rows: &'a [String],
        cursor: Option<&str>,
    ) -> Option<TrashTarget<'a>> {
        if self.files.len() > 1 {
            let path = self.group_target(rows, cursor)?;
            if self.files.iter().any(|p| p.ends_with('/'))
                || rows.iter().filter(|r| self.files.contains(*r)).count() != self.files.len()
            {
                return None;
            }
            return Some(TrashTarget::Group(path));
        }
        let target = self.files.first().map(String::as_str).or(cursor)?;
        let path = rows.iter().find(|r| *r == target)?.as_str();
        Some(if path.ends_with('/') {
            TrashTarget::Folder(path)
        } else {
            TrashTarget::File(path)
        })
    }

    pub(crate) fn group_target<'a>(
        &self,
        rows: &'a [String],
        cursor: Option<&str>,
    ) -> Option<&'a str> {
        if self.files.len() < 2 {
            return None;
        }
        if let Some(cursor) = cursor {
            return rows
                .iter()
                .find(|p| *p == cursor && self.files.contains(*p))
                .map(String::as_str);
        }
        rows.iter()
            .find(|p| self.files.contains(*p))
            .map(String::as_str)
    }

    pub(super) fn set_anchor_if_missing(&mut self, path: String) {
        self.pending_first_row = false;
        self.anchor.get_or_insert(path);
    }
    pub(super) fn hide_other_files(&mut self, v: &Vault) {
        if self.files.iter().any(|p| v.is_other_file(p)) {
            *self = Self::default();
        } else {
            self.anchor.take_if(|p| v.is_other_file(p));
        }
    }
    pub fn refresh(&mut self, v: &Vault, collapsed: &BTreeSet<String>, searching: bool) {
        if searching {
            *self = Self::default();
            return;
        }
        if self.revealed_folder.as_ref().is_some_and(|path| {
            !v.movable_entry(path)
                || path
                    .match_indices('/')
                    .any(|(i, _)| collapsed.contains(&path[..=i]))
        }) {
            self.revealed_folder = None;
        }
        self.files.retain(|p| selectable(v, p, collapsed));
        if self
            .anchor
            .as_ref()
            .is_some_and(|p| !selectable(v, p, collapsed))
        {
            self.anchor = None;
        }
    }
    #[cfg(test)]
    fn select(
        &mut self,
        v: &Vault,
        collapsed: &BTreeSet<String>,
        path: &str,
        m: Modifiers,
    ) -> bool {
        let rows: Vec<_> = v.visible_paths(collapsed).cloned().collect();
        self.select_rows(&rows, v, collapsed, path, m)
    }
    pub(crate) fn in_folder(
        v: &Vault,
        folder: &str,
        folds: &mut BTreeSet<String>,
        rows: &[String],
        action: FolderAction,
        show_other_files: bool,
    ) -> Result<Self, &'static str> {
        if !folder.ends_with('/')
            || !selectable(v, folder, folds)
            || !rows.iter().any(|row| row == folder)
        {
            return Err("Choose a visible folder");
        }
        let files = v.files_in_scope(folder, action.scope, action.notes_only, show_other_files);
        if files.is_empty() {
            return Err("No matching files in this scope");
        }
        // Only open ancestors of actual matches. Do not disturb unrelated folds.
        let before = folds.len();
        folds.remove(folder);
        if action.scope == vault::FolderScope::Subtree && !folds.is_empty() {
            // Look up each collapsed descendant once, even for thousands of sibling files.
            use std::ops::Bound::{Included, Unbounded};
            let open: Vec<_> = folds
                .range(folder.to_owned()..)
                .take_while(|dir| dir.starts_with(folder))
                .filter(|dir| {
                    files
                        .range::<str, _>((Included(dir.as_str()), Unbounded))
                        .next()
                        .is_some_and(|path| path.starts_with(dir.as_str()))
                })
                .cloned()
                .collect();
            for dir in open {
                folds.remove(&dir);
            }
        }
        let mut selection = Self {
            files,
            pending_first_row: true,
            ..Default::default()
        };
        if folds.len() == before {
            selection.resolve_first_row(rows);
        }
        Ok(selection)
    }

    // Only the completed sorted rows know which child comes first after expansion.
    pub(crate) fn resolve_first_row(&mut self, rows: &[String]) -> Option<String> {
        if !std::mem::take(&mut self.pending_first_row) {
            return None;
        }
        self.anchor = rows.iter().find(|path| self.files.contains(*path)).cloned();
        self.anchor.clone()
    }

    pub(super) fn all_files(&mut self, rows: &[String], v: &Vault, folds: &BTreeSet<String>) {
        *self = Self::default();
        for path in rows
            .iter()
            .filter(|p| !p.ends_with('/') && selectable(v, p, folds))
        {
            self.anchor.get_or_insert_with(|| path.clone());
            self.files.insert(path.clone());
        }
    }
    pub(super) fn select_rows(
        &mut self,
        rows: &[String],
        v: &Vault,
        collapsed: &BTreeSet<String>,
        path: &str,
        m: Modifiers,
    ) -> bool {
        self.pending_first_row = false;
        self.revealed_folder = None;
        let toggle = m.alt || crate::hotkeys::primary(m);
        if !toggle && !m.shift {
            self.files.clear();
            self.anchor = Some(path.into());
            return false;
        }
        if !selectable(v, path, collapsed) {
            return true;
        }
        if m.shift {
            if !toggle {
                self.files.clear();
            }
            let anchor = self.anchor.get_or_insert_with(|| path.into());
            if let (Some(a), Some(b)) = (
                rows.iter().position(|p| p == anchor),
                rows.iter().position(|p| p == path),
            ) {
                // A file range must never select an intervening directory and
                // implicitly move its hidden children. Folder ranges select peers.
                let range = &rows[a.min(b)..=a.max(b)];
                let parent = |p: &str| p.trim_end_matches('/').rfind('/').map_or(0, |i| i + 1);
                if anchor.ends_with('/')
                    && path.ends_with('/')
                    && anchor[..parent(anchor)] == path[..parent(path)]
                {
                    self.files.extend(
                        range
                            .iter()
                            .filter(|p| {
                                p.ends_with('/')
                                    && p[..parent(p)] == path[..parent(path)]
                                    && selectable(v, p, collapsed)
                            })
                            .cloned(),
                    );
                } else {
                    self.files.extend(
                        range
                            .iter()
                            .filter(|p| !p.ends_with('/') && selectable(v, p, collapsed))
                            .cloned(),
                    );
                    for p in [anchor.as_str(), path] {
                        if p.ends_with('/') {
                            self.files.insert(p.to_owned());
                        }
                    }
                }
            }
        } else {
            self.anchor = Some(path.into());
            if !self.files.remove(path) {
                self.files.insert(path.into());
            }
        }
        true
    }
}
#[derive(Clone)]
pub(super) struct FileDrag {
    source: String,
    vault: std::sync::Weak<Vault>,
    count: usize,
}
struct Session {
    rows: std::rc::Weak<Vec<String>>,
    owner: AnyWindowHandle,
    desk: WeakEntity<Desk>,
    preview: WeakEntity<FileDrag>,
    paths: BTreeSet<String>,
}
impl Global for Session {}
impl FileDrag {
    pub(super) fn note_paths(
        &self,
        desk: &Desk,
        w: &Window,
        cx: &Context<Desk>,
    ) -> Option<Vec<String>> {
        let session = cx.try_global::<Session>()?;
        let rows = session.rows.upgrade()?;
        if session.owner != w.window_handle()
            || session.desk.entity_id() != cx.entity_id()
            || !desk.accept_tree_transfer(self)
            || !desk.left
            || desk.bookmarks
            || desk.main_search_visible(w, cx)
            || !desk.tree_rows_current()
            || !std::rc::Rc::ptr_eq(&rows, &desk.paths)
            || !session.paths.contains(&self.source)
            || session.paths.len() != self.count
            || self.count > 256
            || (self.count > 1 && session.paths != desk.selection.files)
        {
            return None;
        }
        Some(
            ordered_paths(&rows, &session.paths)?
                .into_iter()
                .cloned()
                .collect(),
        )
    }

    pub(super) fn begin(&self, desk: WeakEntity<Desk>, w: &Window, cx: &mut App) -> Entity<Self> {
        let preview = cx.new(|_| self.clone());
        let paths = if self.count > 1 {
            desk.upgrade()
                .map(|d| d.read(cx).selection.files.clone())
                .unwrap_or_default()
        } else {
            BTreeSet::from([self.source.clone()])
        };
        let rows = desk
            .upgrade()
            .map(|d| std::rc::Rc::downgrade(&d.read(cx).paths))
            .unwrap_or_default();
        cx.set_global(Session {
            rows,
            owner: w.window_handle(),
            desk,
            preview: preview.downgrade(),
            paths,
        });
        preview
    }
}
pub(super) fn dragging(w: &Window, cx: &App) -> bool {
    cx.try_global::<Session>().is_some_and(|s| {
        s.owner.window_id() == w.window_handle().window_id() && s.preview.upgrade().is_some()
    })
}
// Keep explorer ordering independent of whether existing writers may move.
pub(crate) enum NoteOrder<'a> {
    Direct,
    Local(&'a [String]),
    Transfer(&'a [String]),
}

// Use the visual sequence even for descending, date or natural sorts.
// Refuse a stale selection instead of silently dropping missing entries.
pub(crate) fn ordered_paths<'a>(
    rows: &[String],
    paths: &'a BTreeSet<String>,
) -> Option<Vec<&'a String>> {
    let mut missing = paths.iter().collect::<BTreeSet<_>>();
    let mut ordered = Vec::with_capacity(paths.len());
    for row in rows {
        if let Some(path) = missing.take(row) {
            ordered.push(path);
            if missing.is_empty() {
                break;
            }
        }
    }
    missing.is_empty().then_some(ordered)
}

pub(crate) fn selected_canvas_files(
    rows: &[String],
    paths: &BTreeSet<String>,
    anchor: &str,
    canvas: &str,
) -> Result<Vec<String>, &'static str> {
    if paths.is_empty() || paths.len() > 3000 || !paths.contains(anchor) {
        return Err("Select 1-3000 files including treeAnchor");
    }
    if paths.contains(canvas) || paths.iter().any(|p| p.ends_with('/')) {
        return Err("Exclude folders and the destination Canvas from the selection");
    }
    canvas_paths(rows, paths, anchor).ok_or("Selection changed. Refresh desktop_tree")
}

pub(crate) fn canvas_paths(
    rows: &[String],
    paths: &BTreeSet<String>,
    anchor: &str,
) -> Option<Vec<String>> {
    // The card under the pointer stays first. Keep the remaining rows stable.
    let mut ordered = ordered_paths(rows, paths)?;
    let index = ordered.iter().position(|path| path.as_str() == anchor)?;
    ordered[..=index].rotate_right(1);
    Some(ordered.into_iter().cloned().collect())
}

#[derive(Clone)]
pub(crate) enum TreeAim {
    Pointer(Point<Pixels>),
    Insert {
        cursor: drop_text::links::CursorTarget,
        embed: bool,
    },
    Canvas {
        path: String,
        revision: String,
    },
    Editor,
}
pub(super) fn outside(event: &MouseUpEvent, w: &mut Window, cx: &mut App) {
    if event.button != MouseButton::Left || !cx.has_active_drag() {
        return;
    }
    let Some(session) = cx.try_global::<Session>() else {
        return;
    };
    let owner = session.owner;
    if owner.window_id() != w.window_handle().window_id() {
        return;
    }
    let Some(preview) = session.preview.upgrade() else {
        return;
    };
    let drag = preview.read(cx).clone();
    let desk = session.desk.clone();
    let paths = session.paths.clone();
    let rows = session.rows.clone();
    let Some((target, screen)) = tabs::tree_hit(w, event.position, cx) else {
        return;
    };
    let inserted = drop_text::links::across(
        &desk,
        owner,
        (target, screen),
        event.modifiers.alt,
        |d, cx| drag.note_paths(d, w, cx),
        cx,
    );
    cx.stop_active_drag(w);
    cx.stop_propagation();
    if inserted {
        return;
    }
    cx.defer(move |cx| {
        let _ = owner.update(cx, |_, main, cx| {
            let _ = desk.update(cx, |s, cx| {
                if s.accept_tree_transfer(&drag)
                    && paths.contains(&drag.source)
                    && (drag.count == 1 || paths == s.selection.files)
                {
                    let Some(rows) = rows.upgrade().filter(|r| std::rc::Rc::ptr_eq(r, &s.paths))
                    else {
                        return;
                    };
                    if s.receive_tree_drop(
                        &rows,
                        &paths,
                        &drag.source,
                        target,
                        TreeAim::Pointer(screen),
                        main,
                        cx,
                    ) {
                        s.selection = Default::default();
                    }
                    cx.notify()
                }
            });
        });
    });
}

impl Render for FileDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .bg(rgb(0x413b56))
            .text_color(rgb(0xffffff))
            .px_3()
            .py_1()
            .child(if self.count > 1 {
                format!("Файлов · {}", self.count)
            } else {
                self.source.clone()
            })
    }
}
impl Desk {
    pub(super) fn active_tree_path(&self) -> Option<&str> {
        if let Some(link) = self.selected_link(false) {
            return Some(link.path(self));
        }
        if self.empty_index().is_some() || self.graph.is_some() || self.web.active.is_some() {
            return None;
        }
        self.pdf
            .active
            .as_ref()
            .map(|p| &p.path)
            .or_else(|| self.board.as_ref().map(|p| &p.path))
            .or_else(|| self.base.as_ref().map(|p| &p.path))
            .or_else(|| self.tabs.get(self.active).map(|t| &t.n.path))
            .map(String::as_str)
    }
    pub(super) fn reveal_current(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.active_tree_path() {
            self.reveal_tree_path(path.to_owned(), w, cx)
        } else {
            self.status = "Нет активного файла".into()
        }
    }
    pub(super) fn reveal_tree_path(
        &mut self,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.try_reveal_tree_path(path, w, cx);
    }

    pub(super) fn try_reveal_tree_path(
        &mut self,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Err(e) =
            self.v
                .expand_explorer_path(&path, &mut self.collapsed, self.workspace.show_other_files)
        {
            self.status = e;
            return false;
        }
        self.bookmarks = false;
        self.left = true;
        self.selection = Default::default();
        if path.ends_with('/') {
            self.selection.revealed_folder = Some(path.clone());
        }
        self.keep_manual_tree_position();
        self.park_main_search(w, cx);
        self.focus_document(w, cx);
        self.tree_cursor = Some(path.clone());
        self.refresh_at(self.v.clone(), Some(path), cx);
        true
    }
    pub(super) fn tree_drag(&self, path: &str) -> FileDrag {
        FileDrag {
            source: path.into(),
            vault: Arc::downgrade(&self.v),
            count: if self.selection.files.contains(path) {
                self.selection.files.len()
            } else {
                1
            },
        }
    }
    pub(super) fn canvas_drop_paths(
        &self,
        drag: &FileDrag,
        cx: &Context<Self>,
    ) -> Option<Vec<String>> {
        let session = cx.try_global::<Session>()?;
        if !self.workspace.files_enabled
            || !self.workspace.canvas
            || !self.term.is_empty()
            || !drag.vault.ptr_eq(&Arc::downgrade(&self.v))
            || session.desk.upgrade()?.entity_id() != cx.entity_id()
            || session.paths.iter().any(|p| p.ends_with('/'))
            || !session.paths.contains(&drag.source)
            || session.paths.len() != drag.count
            || (drag.count > 1 && session.paths != self.selection.files)
        {
            return None;
        }
        let rows = session.rows.upgrade()?;
        if !std::rc::Rc::ptr_eq(&rows, &self.paths) {
            return None;
        }
        canvas_paths(&rows, &session.paths, &drag.source)
    }
    fn accept_tree_transfer(&self, drag: &FileDrag) -> bool {
        self.workspace.files_enabled
            && drag.vault.ptr_eq(&Arc::downgrade(&self.v))
            && self.move_progress.is_none()
            && self.rename.is_none()
            && self.review.is_none()
            && self.term.is_empty()
            && self.tree_drag(&drag.source).count == drag.count
    }
    pub(super) fn drop_tree(
        &mut self,
        drag: &FileDrag,
        folder: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_move_tree()
            || !self.accept_tree_transfer(drag)
            || (drag.count > 1
                && cx
                    .try_global::<Session>()
                    .is_none_or(|session| session.paths != self.selection.files))
        {
            return;
        }
        let group = drag.count > 1;
        let sources = self
            .selection
            .files
            .iter()
            .filter(|_| group)
            .map(String::as_str)
            .chain(std::iter::once(drag.source.as_str()));
        let Ok(value) = drop_destination(&drag.source, group, sources, folder) else {
            return;
        };
        self.action(Cmd::RenameEntry(drag.source.clone()), w, cx);
        if let Some(r) = &self.rename {
            r.input.update(cx, |q, cx| q.set_value(value, w, cx));
            self.plan_move(w, cx);
        }
    }

    pub(super) fn click_tree_file(
        &mut self,
        path: &str,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.term.is_empty()
            && self
                .selection
                .select_rows(&self.paths, &self.v, &self.collapsed, path, modifiers)
        {
            self.dismiss_hover(cx);
            self.status = format!("Выбрано объектов · {}", self.selection.files.len());
            cx.notify();
            return true;
        }
        false
    }
    pub(super) fn mark_selection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let items: Vec<_> = self
            .paths
            .iter()
            .filter(|p| self.selection.files.contains(*p))
            .cloned()
            .map(|p| {
                if p.ends_with('/') {
                    vault::MarkItem::Target(vault::Bookmark::Folder(p))
                } else {
                    vault::MarkItem::File(p)
                }
            })
            .collect();
        if items.is_empty() || items.len() != self.selection.files.len() {
            self.status = "Дождитесь обновления проводника".into();
            cx.notify();
            return;
        }
        self.place_marks(items, w, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{BTreeSet, Modifiers, Selection, Vault};
    #[test]
    fn tree_snapshot_rejects_rescans_fold_changes_and_in_place_renames() {
        use super::{Arc, Snapshot};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("A")).unwrap();
        std::fs::write(root.join("A/one.md"), "one").unwrap();
        let mut v = Arc::new(Vault::open(root).unwrap());
        let folds = BTreeSet::new();
        let old = Snapshot {
            show_other_files: false,
            dates: None,
            order: Default::default(),
            source: Arc::downgrade(&v),
            collapsed: folds.clone(),
            paths: std::rc::Rc::new(v.tree(&folds, 0)),
        };
        assert!(old.matches(&v, &folds));
        assert!(!old.matches(&v, &BTreeSet::from(["A/".into()])));
        assert!(!old.matches(&Arc::new(Vault::open(root).unwrap()), &folds));
        let p = v.plan_rename("A/one.md", "A/two.md").unwrap();
        Arc::make_mut(&mut v)
            .apply_rename(p, vault::LinkPolicy::Once)
            .unwrap();
        assert!(!old.matches(&v, &folds));
        assert_eq!(v.tree(&folds, 0), ["A/", "A/two.md"]);
    }
    #[test]
    fn rename_requires_current_rows_and_follows_selection_order() {
        let rows = ["z.md", "Folder/", "a.md"].map(str::to_owned);
        let mut s = Selection::default();
        assert_eq!(s.rename_target(&rows, None), None);
        assert_eq!(s.rename_target(&rows, Some("gone.md")), None);
        assert_eq!(s.rename_target(&rows, Some("Folder/")), Some("Folder/"));
        s.files.insert("z.md".into());
        assert_eq!(s.rename_target(&rows, Some("a.md")), Some("z.md"));
        s.files.insert("a.md".into());
        assert_eq!(s.rename_target(&rows, Some("Folder/")), Some("z.md"));
        assert_eq!(s.rename_target(&rows, Some("a.md")), Some("a.md"));
        assert_eq!(s.rename_target(&rows[..2], Some("z.md")), None);
    }

    #[test]
    fn trash_uses_only_visible_selected_entries() {
        use super::{TrashTarget::*, trash_key};
        let rows = ["Docs/", "one.md", "two.md"].map(str::to_owned);
        let mut s = Selection::default();
        assert_eq!(s.trash_target(&rows, None), None);
        assert_eq!(s.trash_target(&rows, Some("gone.md")), None);
        assert_eq!(s.trash_target(&rows, Some("Docs/")), Some(Folder("Docs/")));
        s.files.insert("Docs/".into());
        assert_eq!(s.trash_target(&rows, Some("two.md")), Some(Folder("Docs/")));
        s.files.insert("one.md".into());
        assert_eq!(s.trash_target(&rows, Some("one.md")), None);
        s.files.remove("Docs/");
        assert_eq!(s.trash_target(&rows, None), Some(File("one.md")));
        s.files.insert("two.md".into());
        assert_eq!(s.trash_target(&rows[..2], Some("one.md")), None);
        assert_eq!(s.trash_target(&rows, Some("two.md")), Some(Group("two.md")));
        assert!(trash_key("delete", Modifiers::default()));
        assert!(!trash_key("backspace", Modifiers::default()));
        assert!(!trash_key(
            "delete",
            Modifiers {
                shift: true,
                ..Default::default()
            }
        ));
        assert_eq!(
            trash_key(
                "backspace",
                Modifiers {
                    platform: true,
                    ..Default::default()
                }
            ),
            cfg!(target_os = "macos")
        );
    }

    #[test]
    fn tree_selection_modifiers_pages_and_pruning() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("B")).unwrap();
        for n in 0..203 {
            std::fs::write(root.join(format!("B/{n:03}.md")), "").unwrap();
        }
        for p in ["A.md", "B/фото.png", "C.canvas", "D.md"] {
            std::fs::write(root.join(p), "").unwrap();
        }
        let v = Vault::open(root).unwrap();
        let mut hidden = BTreeSet::new();
        let mut s = Selection::default();
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        assert!(!s.select(&v, &hidden, "A.md", Modifiers::default()));
        assert!(s.select(&v, &hidden, "C.canvas", shift));
        assert_eq!(s.files.len(), 206);
        assert!(s.files.contains("B/фото.png"));
        assert!(!s.files.contains("B/"));
        s.select(&v, &hidden, "C.canvas", alt);
        s.select(&v, &hidden, "D.md", alt);
        assert_eq!(s.files.len(), 206);
        hidden.insert("B/".into());
        s.refresh(&v, &hidden, false);
        assert_eq!(s.files, BTreeSet::from(["A.md".into(), "D.md".into()]));
        s.select(&v, &hidden, "A.md", shift);
        assert_eq!(s.files.len(), 3);
        s.refresh(&v, &hidden, true);
        assert!(s.files.is_empty() && s.anchor.is_none());
    }
}
