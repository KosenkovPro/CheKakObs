use super::*;
use std::collections::BTreeSet;

// Arc::make_mut dissociates weak references even when this is the last
// strong owner. A rescanned vault or an in-place index edit invalidates rows.
pub(super) struct Snapshot {
    pub source: std::sync::Weak<Vault>,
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
    anchor: Option<String>,
}
impl Selection {
    pub fn refresh(&mut self, v: &Vault, collapsed: &BTreeSet<String>, searching: bool) {
        if searching {
            *self = Self::default();
            return;
        }
        self.files.retain(|p| v.visible_file(p, collapsed));
        if self
            .anchor
            .as_ref()
            .is_some_and(|p| !v.visible_file(p, collapsed))
        {
            self.anchor = None;
        }
    }
    fn select(
        &mut self,
        v: &Vault,
        collapsed: &BTreeSet<String>,
        path: &str,
        m: Modifiers,
    ) -> bool {
        let toggle = m.alt || m.control;
        if !toggle && !m.shift {
            self.files.clear();
            self.anchor = Some(path.into());
            return false;
        }
        if !v.visible_file(path, collapsed) {
            return true;
        }
        if m.shift {
            if !toggle {
                self.files.clear();
            }
            let anchor = self.anchor.get_or_insert_with(|| path.into());
            self.files.extend(v.tree_range(anchor, path, collapsed));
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
    let Some(target) = tabs::destination(w, event.position, cx) else {
        return;
    };
    cx.stop_active_drag(w);
    cx.stop_propagation();
    cx.defer(move |cx| {
        let _ = owner.update(cx, |_, main, cx| {
            let _ = desk.update(cx, |s, cx| {
                if s.accept_tree_drag(&drag)
                    && paths.contains(&drag.source)
                    && (drag.count == 1 || paths == s.selection.files)
                {
                    s.send_tree_notes(&paths, &drag.source, target, main, cx);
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
        self.offset = 0;
        self.selection = Default::default();
        self.search_panel = Default::default();
        let query = self.q.read(cx).value();
        if !query.is_empty() {
            self.parked_query = Some(query.to_string());
        }
        self.search_open = false;
        self.term.clear();
        self.q.update(cx, |q, cx| q.set_value("", w, cx));
        self.focus_document(w, cx);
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
    fn accept_tree_drag(&self, drag: &FileDrag) -> bool {
        self.workspace.files_enabled
            && drag.vault.ptr_eq(&Arc::downgrade(&self.v))
            && self.move_progress.is_none()
            && self.rename.is_none()
            && self.review.is_none()
            && !self.special_view()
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
        if !self.accept_tree_drag(drag)
            || (drag.count > 1
                && cx
                    .try_global::<Session>()
                    .is_none_or(|session| session.paths != self.selection.files))
        {
            return;
        }
        let name = drag
            .source
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap();
        let value = if drag.count > 1 {
            if folder.is_empty() {
                "/".into()
            } else {
                folder.into()
            }
        } else {
            if format!("{folder}{name}") == drag.source.trim_end_matches('/')
                || (drag.source.ends_with('/') && folder.starts_with(&drag.source))
            {
                return;
            }
            format!("./{folder}{name}")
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
                .select(&self.v, &self.collapsed, path, modifiers)
        {
            self.dismiss_hover(cx);
            self.status = format!("Выбрано файлов · {}", self.selection.files.len());
            cx.notify();
            return true;
        }
        false
    }
    pub(super) fn mark_selection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let items = self
            .selection
            .files
            .iter()
            .cloned()
            .map(vault::MarkItem::File)
            .collect();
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
