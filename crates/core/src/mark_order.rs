use super::*;
use serde::Deserialize;
mod import;
pub use import::{BookmarkImport, ImportMark};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum MarkItem {
    File(String),
    Target(Bookmark),
    Group(u64),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkRow {
    pub item: MarkItem,
    pub title: String,
    pub depth: usize,
    pub folded: bool,
}

pub enum MarkChange {
    NewGroup(String),
    NewSubgroup(String, u64),
    Place {
        items: Vec<MarkItem>,
        parent: Option<u64>,
        title: String,
    },
    Rename(MarkItem, String),
    Fold(MarkItem),
    FoldAll(bool),
    RemoveGroup(MarkItem),
    Move {
        source: MarkItem,
        before: Option<MarkItem>,
        inside: bool,
    },
}

impl MarkItem {
    pub fn group(&self) -> bool {
        matches!(self, Self::Group(_))
    }
    pub(super) fn relocate(&mut self, moves: &crate::layout::Moves<'_>) -> Result<()> {
        match self {
            Self::Target(Bookmark::Graph(g)) => g.relocate(moves)?,
            Self::File(path)
            | Self::Target(
                Bookmark::Folder(path)
                | Bookmark::Heading { path, .. }
                | Bookmark::Block { path, .. },
            ) => moves.path(path),
            _ => {}
        }
        Ok(())
    }
}

fn label(title: String, required: bool) -> Result<String> {
    let s = title.trim();
    if required && s.is_empty() {
        return Err("Введите название группы".into());
    }
    if s.len() > 1024 || s.chars().any(char::is_control) {
        return Err("Название слишком длинное или содержит управляющие символы".into());
    }
    Ok(s.into())
}

fn branch_end(rows: &[MarkRow], at: usize) -> usize {
    at + 1
        + rows[at + 1..]
            .iter()
            .take_while(|r| r.depth > rows[at].depth)
            .count()
}
fn index(rows: &[MarkRow], key: &MarkItem) -> Result<usize> {
    rows.iter()
        .position(|r| &r.item == key)
        .ok_or("Список закладок изменился".into())
}
pub fn mark_parent(rows: &[MarkRow], item: &MarkItem) -> Option<u64> {
    let i = rows.iter().position(|r| &r.item == item)?;
    let parent = rows[..i].iter().rev().find(|r| r.depth < rows[i].depth)?;
    if let MarkItem::Group(id) = parent.item {
        Some(id)
    } else {
        None
    }
}

fn insert_group(rows: &mut Vec<MarkRow>, title: String, parent: Option<u64>) -> Result<()> {
    let title = label(title, true)?;
    let id = rows
        .iter()
        .filter_map(|row| match row.item {
            MarkItem::Group(id) => Some(id),
            _ => None,
        })
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or("Слишком много групп")?;
    let (at, depth) = if let Some(parent) = parent {
        let i = index(rows, &MarkItem::Group(parent))?;
        if rows[i].depth >= 16 {
            return Err("Слишком много уровней групп".into());
        }
        // Reveal the new group even when the destination was chosen inside a folded branch.
        let mut depth = rows[i].depth + 1;
        for r in rows[..=i].iter_mut().rev() {
            if r.depth < depth {
                r.folded = false;
                depth = r.depth;
                if depth == 0 {
                    break;
                }
            }
        }
        (branch_end(rows, i), rows[i].depth + 1)
    } else {
        (0, 0)
    };
    rows.insert(
        at,
        MarkRow {
            item: MarkItem::Group(id),
            title,
            depth,
            folded: false,
        },
    );
    Ok(())
}

impl Vault {
    pub fn check_mark_files(&self, items: &[MarkItem]) -> Result<()> {
        for item in items {
            if let MarkItem::File(path) = item {
                let p = self.root.join(path);
                if !(self.assets.contains(path)
                    || self.paths.contains(path)
                    || self.canvases.contains(path)
                    || self.bases.contains(path))
                    || !p.is_file()
                    || p.canonicalize().map_err(err)? != p
                {
                    return Err(format!("Файл недоступен · {path}"));
                }
            }
        }
        Ok(())
    }
}
impl Workspace {
    // Older profiles only have the two sets. Reconcile them without a
    // write on open. Each group owns the contiguous rows below its depth.
    pub fn mark_rows(&self) -> Vec<MarkRow> {
        let mut missing: BTreeSet<_> = self
            .bookmarks
            .iter()
            .cloned()
            .map(MarkItem::File)
            .chain(self.targets.iter().cloned().map(MarkItem::Target))
            .collect();
        let mut rows: Vec<_> = self
            .mark_order
            .iter()
            .filter(|r| r.item.group() || missing.remove(&r.item))
            .cloned()
            .collect();
        rows.extend(missing.into_iter().map(|item| MarkRow {
            item,
            title: String::new(),
            depth: 0,
            folded: false,
        }));
        rows
    }
    pub fn sync_marks(&mut self) {
        if !self.mark_order.is_empty() {
            self.mark_order = self.mark_rows();
        }
    }
    pub(crate) fn check_marks(&self) -> Result<()> {
        let mut max_depth = 0;
        let mut unique = BTreeSet::new();
        for r in &self.mark_order {
            if r.depth > max_depth
                || r.depth > 16
                || (!r.item.group() && r.folded)
                || !unique.insert(&r.item)
            {
                return Err("Неверная структура групп закладок".into());
            }
            label(r.title.clone(), r.item.group())?;
            max_depth = r.depth + usize::from(r.item.group());
        }
        Ok(())
    }
    pub fn organize(&mut self, change: MarkChange) -> Result<()> {
        use MarkChange::*;
        let mut rows = self.mark_rows();
        match change {
            Place {
                items,
                parent,
                title,
            } => {
                if items.is_empty() || items.iter().any(MarkItem::group) {
                    return Err("Выберите закладки".into());
                }
                let single = items.len() == 1;
                let title = label(title, false)?;
                if !single && !title.is_empty() {
                    return Err("Для подписи выберите одну закладку".into());
                }
                if single && let Some(i) = rows.iter().position(|r| r.item == items[0]) {
                    if mark_parent(&rows, &items[0]) == parent {
                        rows[i].title = title;
                        self.mark_order = rows;
                        return Ok(());
                    }
                    rows.remove(i);
                }
                let (at, depth) = if let Some(id) = parent {
                    let i = index(&rows, &MarkItem::Group(id))?;
                    if rows[i].depth >= 16 {
                        return Err("Слишком много уровней групп".into());
                    }
                    rows[i].folded = false;
                    (branch_end(&rows, i), rows[i].depth + 1)
                } else {
                    (rows.len(), 0)
                };
                let mut added = Vec::new();
                for item in items {
                    let new = match &item {
                        MarkItem::File(path) => self.bookmarks.insert(path.clone()),
                        MarkItem::Target(mark) => self.targets.insert(mark.clone()),
                        MarkItem::Group(_) => unreachable!(),
                    };
                    if new || single {
                        added.push(MarkRow {
                            item,
                            title: title.clone(),
                            depth,
                            folded: false,
                        });
                    }
                }
                if added.is_empty() {
                    return Ok(());
                }
                rows.splice(at..at, added);
            }
            NewGroup(title) => insert_group(&mut rows, title, None)?,
            NewSubgroup(title, parent) => insert_group(&mut rows, title, Some(parent))?,
            Rename(key, title) => {
                let i = index(&rows, &key)?;
                rows[i].title = label(title, key.group())?;
            }
            FoldAll(folded) => {
                for row in &mut rows {
                    if row.item.group() {
                        row.folded = folded;
                    }
                }
            }
            Fold(key) => {
                let i = index(&rows, &key)?;
                if !key.group() {
                    return Err("Выберите группу".into());
                }
                rows[i].folded = !rows[i].folded;
            }
            RemoveGroup(key) => {
                let i = index(&rows, &key)?;
                if !key.group() {
                    return Err("Выберите группу".into());
                }
                let end = branch_end(&rows, i);
                for r in rows.drain(i..end) {
                    match r.item {
                        MarkItem::File(path) => {
                            self.bookmarks.remove(&path);
                        }
                        MarkItem::Target(target) => {
                            self.targets.remove(&target);
                        }
                        MarkItem::Group(_) => {}
                    }
                }
            }
            Move {
                source,
                before,
                inside,
            } => {
                let start = index(&rows, &source)?;
                let end = branch_end(&rows, start);
                let mut moving = rows.drain(start..end).collect::<Vec<_>>();
                let (at, depth) = if let Some(target) = before {
                    let i = index(&rows, &target)
                        .map_err(|_| "Нельзя перенести группу в себя или в её содержимое")?;
                    if inside {
                        if !target.group() {
                            return Err("Выберите группу".into());
                        }
                        rows[i].folded = false;
                        (branch_end(&rows, i), rows[i].depth + 1)
                    } else {
                        (i, rows[i].depth)
                    }
                } else {
                    (rows.len(), 0)
                };
                let base = moving[0].depth;
                for r in &mut moving {
                    r.depth = r.depth - base + depth;
                    if r.depth > 16 {
                        return Err("Слишком много уровней групп".into());
                    }
                }
                rows.splice(at..at, moving);
            }
        }
        self.mark_order = rows;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MarkChange::*;
    use MarkItem::*;
    #[test]
    fn disabled_bookmarks_move_together_or_keep_all_titles_on_collision() {
        let mut ws = Workspace {
            bookmarks_enabled: false,
            ..Default::default()
        };
        ws.bookmarks.extend(["A/a.md".into(), "B/a.md".into()]);
        ws.targets.insert(Bookmark::Folder("A/".into()));
        ws.targets
            .insert(Bookmark::block("A/a.md", "Text ^id", 0).unwrap());
        ws.organize(NewGroup("Проект".into())).unwrap();
        ws.organize(Rename(File("A/a.md".into()), "Первый".into()))
            .unwrap();
        ws.organize(Rename(File("B/a.md".into()), "Второй".into()))
            .unwrap();
        let original = ws.clone();
        let collision = [("A/".into(), "B/".into())];
        assert!(ws.bookmark_move_warning(&collision).is_some());
        assert!(ws.relocate_bookmark_paths(&collision).is_err());
        assert_eq!(ws, original);
        let moves = [("A/".into(), "B/".into()), ("B/".into(), "C/".into())];
        assert!(ws.relocate_bookmark_paths(&moves).unwrap());
        assert!(!ws.bookmarks_enabled);
        for (path, title) in [("B/a.md", "Первый"), ("C/a.md", "Второй")] {
            assert!(
                ws.mark_order
                    .iter()
                    .any(|r| r.item == File(path.into()) && r.title == title)
            );
        }
        assert!(ws.targets.contains(&Bookmark::Folder("B/".into())));
        assert!(
            ws.targets
                .contains(&Bookmark::block("B/a.md", "Text ^id", 0).unwrap())
        );
        let undo = moves.map(|(from, to)| (to, from));
        assert!(ws.relocate_bookmark_paths(&undo).unwrap());
        assert_eq!(ws, original);
    }

    #[test]
    fn place_bookmarks_preserves_existing_groups_and_input_order() {
        let mut ws = Workspace::default();
        ws.organize(NewGroup("Личное".into())).unwrap();
        ws.organize(NewGroup("Отчёты".into())).unwrap();
        let file = |s: &str| File(s.into());
        let a = file("A.md");
        let b = file("B.png");
        let c = file("C.md");
        let place = |items, parent, title: &str| Place {
            items,
            parent,
            title: title.into(),
        };
        ws.organize(place(vec![a.clone()], Some(1), "Моя запись"))
            .unwrap();
        ws.organize(place(
            vec![c.clone(), a.clone(), b.clone(), c.clone()],
            Some(2),
            "",
        ))
        .unwrap();
        let rows = ws.mark_rows();
        assert_eq!(
            rows.iter().map(|r| r.item.clone()).collect::<Vec<_>>(),
            [Group(2), c.clone(), b.clone(), Group(1), a.clone()]
        );
        assert_eq!(rows[4].title, "Моя запись");
        let original = ws.clone();
        assert!(
            ws.organize(place(vec![a.clone()], Some(7), "Новая"))
                .is_err()
        );
        assert_eq!(original, ws);
        ws.organize(place(vec![a.clone()], Some(2), "Идея"))
            .unwrap();
        assert_eq!(mark_parent(&ws.mark_rows(), &a), Some(2));
        ws.organize(place(vec![c.clone()], Some(2), "Первая"))
            .unwrap();
        assert_eq!(ws.mark_rows()[1].title, "Первая");
        ws.organize(place(vec![a.clone()], None, "")).unwrap();
        assert_eq!(mark_parent(&ws.mark_rows(), &a), None);
        assert!(ws.mark_rows().last().unwrap().title.is_empty());
    }
    #[test]
    fn nested_order_and_rename_survive_reload() {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let original = v.workspace().unwrap();
        let mut ws = original.clone();
        let a = File("A.md".into());
        let b = File("B.md".into());
        let h = Target(Bookmark::heading("A.md", "# Раздел", 0).unwrap());
        ws.bookmarks.extend(["A.md".into(), "B.md".into()]);
        ws.targets
            .insert(Bookmark::heading("A.md", "# Раздел", 0).unwrap());
        ws.organize(NewGroup("Дом".into())).unwrap();
        ws.organize(NewGroup("Работа".into())).unwrap();
        ws.organize(Rename(a.clone(), "План".into())).unwrap();
        for (src, to, inside) in [
            (a.clone(), Group(1), true),
            (h.clone(), a.clone(), false),
            (Group(1), Group(2), true),
        ] {
            ws.organize(Move {
                source: src,
                before: Some(to),
                inside,
            })
            .unwrap();
        }
        let prior = ws.clone();
        assert!(
            ws.organize(Move {
                source: Group(2),
                before: Some(Group(1)),
                inside: true
            })
            .is_err()
        );
        assert_eq!(ws, prior);
        ws.organize(Fold(Group(2))).unwrap();
        assert!(ws.relocate_bookmarks("A.md", "Новое.md"));
        v.save_workspace(&original, &ws).unwrap();
        let mut loaded = Vault::open(dir.path()).unwrap().workspace().unwrap();
        assert_eq!(loaded, ws);
        let rows = loaded.mark_rows();
        assert!(rows[0].folded);
        assert_eq!(
            rows.iter().map(|r| r.depth).collect::<Vec<_>>(),
            [0, 1, 2, 2, 0]
        );
        assert_eq!(rows[3].title, "План");
        assert_eq!(rows[3].item, File("Новое.md".into()));
        assert_eq!(
            rows[2].item,
            Target(Bookmark::heading("Новое.md", "# Раздел", 0).unwrap())
        );
        loaded.organize(RemoveGroup(Group(2))).unwrap();
        assert_eq!(loaded.mark_rows()[0].item, b);
        assert!(loaded.targets.is_empty());
        assert_eq!(loaded.bookmarks.len(), 1);
    }
}
