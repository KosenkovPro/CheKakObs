use super::*;
use std::collections::BTreeSet;

// Shared by the two virtualized explorers. Keep one row in common between pages.
pub(crate) fn page_step(scroll: &UniformListScrollHandle, row_height: f32) -> usize {
    let height = scroll.0.borrow().base_handle.bounds().size.height;
    ((f32::from(height) / row_height).floor() as usize).saturating_sub(1).max(1)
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
    if paths.into_iter().any(|p| p.ends_with('/') && folder.starts_with(p)) {
        return Err("Cannot move a folder into itself");
    }
    if group {
        return Ok(if folder.is_empty() { "/".into() } else { folder.to_owned() });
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
    pub collapsed: BTreeSet<String>,
    pub paths: std::rc::Rc<Vec<String>>,
}
impl Snapshot {
    pub fn matches(&self, v: &Arc<Vault>, folds: &BTreeSet<String>) -> bool {
        self.source.ptr_eq(&Arc::downgrade(v)) && self.collapsed == *folds
    }
}

#[derive(Default)]
pub(super) struct Selection {
    pub files: BTreeSet<String>,
    pub revealed_folder: Option<String>,
    pub(super) anchor: Option<String>,
}
pub(super) fn selectable(v: &Vault, path: &str, collapsed: &BTreeSet<String>) -> bool {
    if let Some(dir) = path.strip_suffix('/') {
        v.all_folder_paths().contains(path)
            && !dir
                .match_indices('/')
                .any(|(i, _)| collapsed.contains(&dir[..=i]))
    } else {
        v.visible_file(path, collapsed)
    }
}
impl Selection {
    pub(crate) fn group_target<'a>(&self, rows: &'a [String], cursor: Option<&str>) -> Option<&'a str> {
        if self.files.len() < 2 {
            return None;
        }
        if let Some(cursor) = cursor {
            return rows.iter().find(|p| *p == cursor && self.files.contains(*p)).map(String::as_str);
        }
        rows.iter().find(|p| self.files.contains(*p)).map(String::as_str)
    }

    pub(super) fn set_anchor_if_missing(&mut self, path: String) {
        self.anchor.get_or_insert(path);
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
    pub(super) fn all_files(&mut self, rows: &[String], v: &Vault, folds: &BTreeSet<String>) {
        *self = Self::default();
        for path in rows.iter().filter(|p| v.visible_file(p, folds)) {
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
        self.revealed_folder = None;
        let toggle = m.alt || m.control || m.platform;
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
                            .filter(|p| v.visible_file(p, collapsed))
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
    owner: AnyWindowHandle,
    desk: WeakEntity<Desk>,
    preview: WeakEntity<FileDrag>,
    paths: BTreeSet<String>,
}
impl Global for Session {}
impl FileDrag {
    pub(super) fn begin(&self, desk: WeakEntity<Desk>, w: &Window, cx: &mut App) -> Entity<Self> {
        let preview = cx.new(|_| self.clone());
        let paths = if self.count > 1 {
            desk.upgrade()
                .map(|d| d.read(cx).selection.files.clone())
                .unwrap_or_default()
        } else {
            BTreeSet::from([self.source.clone()])
        };
        cx.set_global(Session {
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
#[derive(Clone)]
pub(crate) enum TreeAim {
    Pointer(Point<Pixels>),
    Canvas { path: String, revision: String },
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
    let Some((target, screen)) = tabs::tree_hit(w, event.position, cx) else {
        return;
    };
    cx.stop_active_drag(w);
    cx.stop_propagation();
    cx.defer(move |cx| {
        let _ = owner.update(cx, |_, main, cx| {
            let _ = desk.update(cx, |s, cx| {
                if s.accept_tree_transfer(&drag)
                    && paths.contains(&drag.source)
                    && (drag.count == 1 || paths == s.selection.files)
                {
                    if s.receive_tree_drop(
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
        if let Err(e) = self.v.expand_tree_path(&path, &mut self.collapsed) {
            self.status = e;
            return;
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
        Some(
            std::iter::once(drag.source.clone())
                .chain(session.paths.iter().filter(|p| **p != drag.source).cloned())
                .collect(),
        )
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
        if self.special_view() || !self.accept_tree_transfer(drag)
            || (drag.count > 1
                && cx
                    .try_global::<Session>()
                    .is_none_or(|session| session.paths != self.selection.files))
        {
            return;
        }
        let group = drag.count > 1;
        let sources = self.selection.files.iter().filter(|_| group).map(String::as_str)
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
