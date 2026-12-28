use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use vault::{Bookmark, MarkRow};

const STALE: &str = "Bookmarks changed. Refresh desktop_bookmarks.";
const INVALID: &str = "Unavailable bookmark operation or arguments";

fn index(a: &Value, key: &str) -> Result<usize, &'static str> {
    a[key]
        .as_u64()
        .and_then(|i| usize::try_from(i).ok())
        .ok_or(INVALID)
}
fn target(item: &MarkItem) -> Value {
    match item {
        MarkItem::File(path) => json!({"kind":"file","path":path}),
        MarkItem::Group(_) => json!({"kind":"group"}),
        MarkItem::Target(mark) => match mark {
            Bookmark::Folder(path) => json!({"kind":"folder","path":path}),
            Bookmark::Graph(g) => json!({"kind":"graph","state":g.state()}),
            Bookmark::Link(url) => json!({"kind":"link","url":url}),
            Bookmark::Search {
                term,
                case_sensitive,
            } => json!({"kind":"search","query":term,"caseSensitive":case_sensitive}),
            Bookmark::Heading {
                path,
                trail,
                occurrence,
            } => json!({"kind":"heading","path":path,"trail":trail,"occurrence":occurrence}),
            Bookmark::Block { path, id } => json!({"kind":"block","path":path,"id":id}),
        },
    }
}
fn row_info(i: usize, row: &MarkRow, visible: bool) -> Value {
    json!({"index":i,"title":row.title,"depth":row.depth,"folded":row.folded,"visible":visible,"target":target(&row.item)})
}

impl Desk {
    fn bookmark_token(&self, snapshot: &bookmarks::Rows, cx: &App) -> String {
        let form = self.mark_edit.as_ref().map(|e| {
            json!([
                format!("{:?}", e.input.entity_id()),
                e.input.read(cx).value().as_ref(),
                e.parent,
                e.removing,
                e.error
            ])
        });
        let moving = self
            .mark_transfer
            .as_ref()
            .filter(|d| self.valid_mark_drag(d))
            .map(|d| &d.item);
        digest_hex(&json!([snapshot.stamp(), form, moving]).to_string())
    }
    fn check_mark_action(
        &self,
        a: &Value,
        cx: &App,
    ) -> Result<std::rc::Rc<bookmarks::Rows>, &'static str> {
        if !self.workspace.bookmarks_enabled
            || self.rename.is_some()
            || self.review.is_some()
            || self.history_blocks_dialogs()
            || self.trash.is_some()
            || self.drafts.is_some()
            || self.deleting.is_some()
            || self.mcp_background_except_marks()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self
                .mark_edit
                .as_ref()
                .is_some_and(|e| e.input.read(cx).is_composing())
        {
            return Err("Finish current operation first");
        }
        let snapshot = self.visible_marks();
        if a["token"] != self.bookmark_token(&snapshot, cx) {
            return Err(STALE);
        }
        Ok(snapshot)
    }
    pub(crate) fn checked_mark_open(
        &self,
        a: &Value,
        cx: &App,
    ) -> Result<(std::rc::Rc<bookmarks::Rows>, MarkItem), &'static str> {
        check_parameters(a, &["index", "view", "duplicate", "url"])?;
        if a["operation"] != "open" || self.mark_edit.is_some() || a.get("path").is_some() {
            return Err(INVALID);
        }
        let snapshot = self.check_mark_action(a, cx)?;
        let item = self
            .workspace
            .mark_rows()
            .get(index(a, "index")?)
            .ok_or(INVALID)?
            .item
            .clone();
        if let MarkItem::Target(Bookmark::Link(url)) = &item {
            if a["url"] != url.as_str() {
                return Err("Opening a web bookmark requires its exact URL");
            }
        } else if a.get("url").is_some() {
            return Err(INVALID);
        }
        if matches!(&item, MarkItem::Target(Bookmark::Search { .. }))
            && !self.workspace.search_enabled
            || matches!(&item, MarkItem::Target(Bookmark::Graph(_))) && !self.workspace.graph
            || matches!(&item, MarkItem::Target(Bookmark::Link(_))) && !self.workspace.web
        {
            return Err("Enable the corresponding bookmark target module first");
        }
        if item.group() {
            return Err("Use fold for groups");
        }
        if a["duplicate"] == true
            && !matches!(&item,MarkItem::File(p) if self.v.contains_note(p))
            && !matches!(
                item,
                MarkItem::Target(Bookmark::Heading { .. } | Bookmark::Block { .. })
            )
        {
            return Err(INVALID);
        }
        Ok((snapshot, item))
    }

    fn read_bookmarks(&self, a: &Value, cx: &App) -> Reply {
        if !self.workspace.bookmarks_enabled {
            return Err("Enable bookmarks first");
        }
        let snapshot = self.visible_marks();
        let token = self.bookmark_token(&snapshot, cx);
        let offset = index(a, "offset").unwrap_or(0);
        let limit = index(a, "limit").unwrap_or(25);
        if (offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        let rows = self.workspace.mark_rows();
        let position = |item: &MarkItem| rows.iter().position(|r| r.item == *item);
        let mut out = json!({"token":token,"panel":self.left&&self.bookmarks,"visibleCount":snapshot.rows.len(),
            "moving":self.mark_transfer.as_ref().filter(|d|self.valid_mark_drag(d)).and_then(|d|position(&d.item))});
        let mut removed = None;
        if let Some(e) = &self.mark_edit {
            let at = e.key.as_ref().and_then(position);
            let current = e.rows == rows
                && e.outline
                    .as_ref()
                    .is_none_or(|o| o.source(self, cx).is_some());
            if current
                && e.removing
                && let Some(i) = at
            {
                removed = Some((i, e.removal_count().ok_or(STALE)?))
            }
            let title = e.input.read(cx).value();
            out["form"] = json!({"mode":if e.removing{"removeGroup"}else if e.items.is_empty(){if at.is_some(){"renameGroup"}else{"newGroup"}}else if at.is_some(){"edit"}else{"add"},
                "index":at,"parent":e.parent.and_then(|id|position(&MarkItem::Group(id))),
                "title":(title.len()<=4096).then_some(title.as_ref()),"error":e.error,"current":current,
                "composing":e.input.read(cx).is_composing(),"count":removed.map_or(e.items.len(),|(_,n)|n)});
        }
        let (total, (items, next)) = if a["pending"] == true {
            let e = self.mark_edit.as_ref().ok_or(INVALID)?;
            if let Some((at, n)) = removed {
                let records = rows[at..at + n]
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(limit)
                    .map(|(i, r)| row_info(i + at, r, snapshot.visible(i + at)));
                (n, record_page(a, offset, n, records)?)
            } else {
                let n = e.items.len();
                (
                    n,
                    record_page(
                        a,
                        offset,
                        n,
                        e.items.iter().skip(offset).take(limit).map(target),
                    )?,
                )
            }
        } else {
            let records = rows
                .iter()
                .enumerate()
                .skip(offset)
                .take(limit)
                .map(|(i, r)| row_info(i, r, snapshot.visible(i)));
            (rows.len(), record_page(a, offset, rows.len(), records)?)
        };
        if offset > total {
            return Err(INVALID);
        }
        out["total"] = json!(total);
        out["items"] = json!(items);
        out["nextOffset"] = json!(next);
        Ok(out)
    }

    pub(crate) fn mcp_bookmarks(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if name == "desktop_bookmarks" {
            return self.read_bookmarks(a, cx);
        }
        let op = a["operation"].as_str().ok_or(INVALID)?;
        if op == "open" {
            if a["duplicate"] == true {
                return Err("Duplicate requires a separate note window");
            }
            let (_, item) = self.checked_mark_open(a, cx)?;
            let cmd = match item {
                MarkItem::File(path) => Cmd::Open(path),
                MarkItem::Target(mark) => Cmd::VisitMark(mark),
                _ => return Err(INVALID),
            };
            self.action(cmd, w, cx);
            return Ok(json!({"state":"dispatched"}));
        }
        let snapshot = self.check_mark_action(a, cx)?;
        let allowed: &[&str] = match op {
            "file" | "folder" | "group" | "cancel" | "cancelMove" => &[],
            "edit" | "pickUp" => &["index"],
            "remove" => &["index", "reviewed"],
            "fold" => &["index", "folded"],
            "foldAll" => &["folded"],
            "move" => &["index", "before", "inside"],
            "set" => &["title", "parent", "root"],
            "apply" => &["reviewed", "count"],
            _ => return Err(INVALID),
        };
        check_parameters(a, allowed)?;
        if a.get("path").is_some() != matches!(op, "file" | "folder") {
            return Err(INVALID);
        }
        let rows = self.workspace.mark_rows();
        let item = |k: &str| {
            rows.get(index(a, k)?)
                .map(|r| r.item.clone())
                .ok_or(INVALID)
        };
        if let Some(e) = &self.mark_edit {
            if op == "cancel" {
                self.change_mark(Action::Cancel, w, cx);
                cx.notify();
                return Ok(json!({"state":"cancelled"}));
            }
            if e.rows != rows {
                return Err(STALE);
            }
            match op {
                "set" if !e.removing => {
                    let title = a["title"].as_str();
                    let root = a["root"] == true;
                    let group = a.get("parent").is_some();
                    if (title.is_none() && !root && !group)
                        || (root && group)
                        || (!e.can_choose_parent() && (root || group))
                        || title.is_some_and(|s| {
                            e.items.len() > 1 || s.len() > 1024 || s.chars().any(char::is_control)
                        })
                    {
                        return Err(INVALID);
                    }
                    let parent = if group {
                        let MarkItem::Group(id) = item("parent")? else {
                            return Err(INVALID);
                        };
                        Some(id)
                    } else {
                        None
                    };
                    if let Some(s) = title {
                        e.input.update(cx, |v, cx| v.set_value(s.to_owned(), w, cx))
                    }
                    if root || group {
                        self.change_mark(Action::Choose(parent), w, cx)
                    }
                    cx.notify();
                    return Ok(json!({"state":"editing"}));
                }
                "apply" if a["reviewed"] == true => {
                    if e.removing {
                        if Some(index(a, "count")?) != e.removal_count() {
                            return Err("Confirm the entire group including its descendants");
                        }
                    } else if a.get("count").is_some() {
                        return Err(INVALID);
                    }
                    self.change_mark(Action::Apply, w, cx);
                    cx.notify();
                    return Ok(match &self.mark_edit {
                        Some(e) => json!({"state":"rejected","error":e.error}),
                        None => json!({"state":"saved"}),
                    });
                }
                _ => return Err("Finish or cancel the bookmark form first"),
            }
        }
        let change = match op {
            "file" | "folder" => {
                let path = a["path"].as_str().ok_or(INVALID)?;
                let target = if op == "folder" {
                    if !path.ends_with('/')
                        || self
                            .v
                            .expand_tree_path(path, &mut Default::default())
                            .is_err()
                    {
                        return Err(INVALID);
                    }
                    MarkItem::Target(Bookmark::Folder(path.to_owned()))
                } else {
                    let key = MarkItem::File(path.to_owned());
                    self.v
                        .check_mark_files(std::slice::from_ref(&key))
                        .map_err(|_| INVALID)?;
                    key
                };
                self.place_marks(vec![target], w, cx);
                None
            }
            "group" => {
                self.edit_mark(None, false, w, cx);
                None
            }
            "edit" => {
                self.change_mark(Action::Rename(item("index")?), w, cx);
                None
            }
            "remove" => {
                let key = item("index")?;
                if !key.group() && a["reviewed"] != true {
                    return Err("Confirm bookmark removal with reviewed=true");
                }
                self.change_mark(Action::Remove(key.clone()), w, cx);
                cx.notify();
                if !key.group() {
                    return Ok(
                        if self.workspace.mark_rows().iter().any(|r| r.item == key) {
                            json!({"state":"error","error":self.status})
                        } else {
                            json!({"state":"removed"})
                        },
                    );
                }
                None
            }
            "fold" => {
                let i = index(a, "index")?;
                let row = rows.get(i).filter(|r| r.item.group()).ok_or(INVALID)?;
                if row.folded == a["folded"].as_bool().ok_or(INVALID)? {
                    return Ok(json!({"state":"unchanged"}));
                }
                Some(MarkChange::Fold(row.item.clone()))
            }
            "foldAll" => Some(MarkChange::FoldAll(a["folded"].as_bool().ok_or(INVALID)?)),
            "move" => {
                let source = item("index")?;
                let inside = a["inside"] == true;
                let before = a.get("before").map(|_| item("before")).transpose()?;
                if inside && !before.as_ref().is_some_and(MarkItem::group) {
                    return Err(INVALID);
                }
                Some(MarkChange::Move {
                    source,
                    before,
                    inside,
                })
            }
            "pickUp" => {
                let row = rows.get(index(a, "index")?).ok_or(INVALID)?;
                let label = if !row.title.is_empty() {
                    row.title.clone()
                } else {
                    match &row.item {
                        MarkItem::Target(m) => bookmarks::target_label(m),
                        MarkItem::File(p) => p.clone(),
                        _ => return Err(INVALID),
                    }
                };
                self.mark_transfer = Some(std::rc::Rc::new(Drag {
                    snapshot: std::rc::Rc::downgrade(&snapshot),
                    item: row.item.clone(),
                    label,
                }));
                cx.notify();
                return Ok(json!({"state":"moving"}));
            }
            "cancelMove" => {
                self.mark_transfer = None;
                cx.notify();
                return Ok(json!({"state":"cancelled"}));
            }
            _ => return Err(INVALID),
        };
        if let Some(change) = change {
            return Ok(if self.save_mark_change(change, cx) {
                json!({"state":"saved"})
            } else {
                json!({"state":"error","error":self.status})
            });
        }
        if self.mark_edit.is_none() {
            return Err(INVALID);
        }
        Ok(json!({"state":"editing"}))
    }
}
