//! Navigation points are snapshots of a specific note revision. Never infer
//! line numbers from a newer buffer or load a closed file just to draw a menu.
use super::*;
use crate::mcp_session::record_page;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub(crate) struct Point<'a> {
    pub path: &'a str,
    pub linked: Option<u64>,
    pub view: Option<&'a vault::View>,
    pub editor: Option<EntityId>,
}

impl<'a> Point<'a> {
    pub(super) fn from_visit(entry: &'a vault::Visit) -> Self {
        let (linked, view) = match entry {
            vault::Visit::Path(_) => (None, None),
            vault::Visit::At(v) => (None, Some(v.as_ref())),
            vault::Visit::Linked { linked, view } => (Some(*linked), Some(view.as_ref())),
        };
        Self {
            path: entry.path(),
            linked,
            view,
            editor: None,
        }
    }

    pub(crate) fn preview(&self) -> vault::PreviewTarget {
        match (self.view, self.offset()) {
            (Some(view), Some(byte)) if !view.revision.is_empty() => vault::PreviewTarget::Visit {
                path: self.path.to_owned(),
                revision: view.revision.clone(),
                byte,
            },
            _ => vault::PreviewTarget::File(self.path.to_owned(), None),
        }
    }

    pub(super) fn offset(&self) -> Option<usize> {
        let v = self.view?;
        if v.reading == Some(true) {
            Some(v.reading_anchor.map_or(0, |(at, _)| at))
        } else {
            v.selections
                .first()
                .map(|&(a, b, reversed)| if reversed { a } else { b })
        }
    }
}

pub(crate) struct Previews<'a> {
    desk: &'a Desk,
    tabs: HashMap<&'a str, &'a Tab>,
    revisions: HashMap<EntityId, Option<String>>,
}
pub(super) struct Location {
    pub line: usize,
    pub column_utf16: usize,
    pub character: usize,
    pub snippet: String,
}

impl<'a> Previews<'a> {
    pub fn new(desk: &'a Desk) -> Self {
        Self {
            desk,
            tabs: desk
                .tabs
                .iter()
                .chain(desk.linked_sources.values())
                .map(|t| (t.n.path.as_str(), t))
                .collect(),
            revisions: HashMap::new(),
        }
    }
    pub(super) fn preview_enabled(&self) -> bool {
        self.desk.workspace.page_preview
    }

    pub(super) fn preview_hint(&self) -> &'static str {
        self.desk
            .appearance
            .language
            .text("Alt+щелчок · Предпросмотр", "Alt-click · Preview")
    }

    pub(super) fn language(&self) -> vault::UiLanguage {
        self.desk.appearance.language
    }

    pub(super) fn line(&mut self, point: &Point<'_>, cx: &App) -> Option<Location> {
        let at = point.offset()?;
        let view = point.view?;
        let t = match point.editor {
            Some(id) => self.desk.link_source(id)?,
            None => *self.tabs.get(point.path)?,
        };
        if t.n.path != point.path || t.opening || t.conflict.is_some() {
            return None;
        }
        let e = t.e.read(cx);
        if e.is_composing() {
            return None;
        }
        let revision = self
            .revisions
            .entry(t.e.entity_id())
            .or_insert_with(|| self.desk.v.buffer_revision(&t.n, &e.value()).ok())
            .as_ref()?;
        let text = e.text();
        if *revision != view.revision || at > text.len() || !text.is_char_boundary(at) {
            return None;
        }
        let row = text.byte_to_line_idx(at, ropey::LineType::LF);
        let start = text.line_to_byte_idx(row, ropey::LineType::LF);
        let character = text.byte_to_char_idx(at);
        let column_utf16 = text.byte_to_utf16_idx(at) - text.byte_to_utf16_idx(start) + 1;
        // Bound both the work and the excerpt on very long logical lines.
        // Shift the excerpt only when the cursor would be near its right edge.
        let first = text.byte_to_char_idx(start);
        let left = if character - first > 72 {
            text.char_to_byte_idx(character - 40)
        } else {
            start
        };
        let mut chars = text
            .slice(left..)
            .chars()
            .take_while(|c| !matches!(c, '\n' | '\r'));
        let mut snippet = chars
            .by_ref()
            .take(96)
            .collect::<String>()
            .trim()
            .to_owned();
        if left > start {
            snippet.insert(0, '…');
        }
        if chars.next().is_some() {
            snippet.push('…')
        }
        Some(Location {
            line: row + 1,
            column_utf16,
            character,
            snippet,
        })
    }
}

// Both stacks keep their nearest stop last. Going back N stops must
// make the intermediate visits reachable in their original order.
pub(crate) fn transfer<T>(
    from: &mut Vec<T>,
    to: &mut Vec<T>,
    distance: usize,
    origin: Option<T>,
) -> Option<T> {
    if distance >= from.len() {
        return None;
    }
    to.extend(origin);
    to.extend(from.drain(from.len() - distance..).rev());
    from.pop()
}

pub(crate) enum Outcome {
    Unchanged,
    PathOnly,
    Position(bool),
}
impl Outcome {
    pub(crate) fn reply(self) -> Value {
        let restored = match self {
            Self::Position(ok) => Some(ok),
            _ => None,
        };
        json!({"moved":!matches!(self,Self::Unchanged),"positionRestored":restored})
    }
}
pub(crate) enum Action {
    Read(Value),
    Go(usize),
    Forget(forget::Forget),
    Preview(vault::PreviewTarget),
}
pub(crate) fn direction(a: &Value) -> Result<bool, &'static str> {
    match a["direction"].as_str() {
        Some("back") => Ok(true),
        Some("forward") => Ok(false),
        _ => Err("Specify history direction"),
    }
}

pub(crate) fn inspect(
    d: &Desk,
    name: &str,
    a: &Value,
    owner: String,
    entries: Vec<Point<'_>>,
    local: Option<&in_place::Local>,
    cx: &App,
) -> Result<Action, &'static str> {
    let total = entries.len();
    let mut sha = Sha256::new();
    sha.update(json!([owner, a["direction"], a["view"], a["group"], total]).to_string());
    for point in &entries {
        sha.update(
            serde_json::to_vec(&(
                point.path,
                point.linked,
                point.view,
                point.editor.map(|e| format!("{e:?}")),
            ))
            .map_err(|_| "Navigation snapshot unavailable")?,
        );
    }
    let token = sha
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    if (name == "desktop_travel"
        || offset != 0
        || a.get("itemOffset").is_some()
        || a.get("token").is_some())
        && a["token"] != token
    {
        return Err("Navigation changed. Read desktop_navigation again.");
    }
    if name == "desktop_travel" {
        if action_blocked(d, cx) {
            return Err("Finish current operation before navigating");
        }
        let i = a["index"].as_u64().ok_or("Specify index")? as usize;
        if !entries.get(i).is_some_and(|p| a["path"] == p.path) {
            return Err("Check index and path");
        }
        if let Some(flag) = a.get("inPlace") {
            if !flag.is_boolean() {
                return Err("Expected boolean inPlace");
            }
            if flag == true {
                if ["preview", "forget", "reviewed"]
                    .iter()
                    .any(|key| a.get(*key).is_some())
                {
                    return Err("Omit preview, forget and reviewed for inPlace");
                }
                if !local.is_some_and(|here| here.accepts(&entries[i])) {
                    return Err("Choose an inPlaceAvailable entry in a background editor");
                }
            }
        }
        if let Some(action) = forget::Forget::parse(a, i)? {
            return Ok(Action::Forget(action));
        }
        return match a.get("preview") {
            Some(Value::Bool(true)) => Ok(Action::Preview(entries[i].preview())),
            None | Some(Value::Bool(false)) => Ok(Action::Go(i)),
            _ => Err("Expected boolean preview"),
        };
    }
    if offset > total {
        return Err("Invalid history offset");
    }
    let limit = a["limit"].as_u64().unwrap_or(25) as usize;
    let mut previews = Previews::new(d);
    let records=entries.iter().enumerate().skip(offset).take(limit).map(|(index,p)|{
        let line=previews.line(p,cx);
        json!({"index":index,"path":p.path,"linked":p.linked.is_some(),"reading":p.view.and_then(|v|v.reading),
        "inPlaceAvailable":local.is_some_and(|here| here.accepts(p)),
        "savedByte":p.offset(),"line":line.as_ref().map(|v|v.line),
        "columnUtf16":line.as_ref().map(|v|v.column_utf16),
        "character":line.as_ref().map(|v|v.character),"snippet":line.map(|v|v.snippet)})
    });
    let (items, next) = record_page(a, offset, total, records)?;
    Ok(Action::Read(
        json!({"direction":a["direction"],"items":items,"total":total,"nextOffset":next,"token":token,"previewEnabled":d.workspace.page_preview}),
    ))
}

impl Desk {
    pub(crate) fn mcp_navigation(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let back = direction(a)?;
        let side = usize::from(self.split.as_ref().is_some_and(|p| p.state.second_active));
        let pane = if let Some(group) = a["group"].as_u64() {
            if a.get("view").is_some() {
                return Err("Specify group or view, not both");
            }
            let id = *self
                .grid
                .group_order()
                .get((group as usize).checked_sub(1).ok_or("Invalid group")?)
                .ok_or("Invalid group")?;
            if id == side {
                PaneTarget::Active
            } else if id < 2 {
                PaneTarget::Secondary
            } else {
                PaneTarget::Branch(self.grid.branches[id - 2].1.mirror.entity_id())
            }
        } else {
            PaneTarget::Active
        };
        let (owner, stack) =
            VisitMenu::source(self, pane, back).ok_or("No navigation for this pane")?;
        let entries = stack.iter().rev().map(Point::from_visit).collect();
        let identity = format!(
            "{:p}/{:p}/{:?}/{side}/{:?}/{:?}/{:?}/{:?}",
            owner.vault.as_ptr(),
            owner.group.as_ptr(),
            owner.editor,
            self.grid.group_order(),
            self.selected_link(false).map(|l| l.visit_id),
            self.active_tree_path(),
            pane.pane(self).map(|p| (
                &p.state.selected,
                &p.state.selected_file,
                &p.state.empty_tabs
            ))
        );
        let identity = format!(
            "{identity}/{:?}",
            self.pane_link(pane).map(|link| link.visit_id)
        );
        let local = if name == "desktop_navigation" || a["inPlace"] == true {
            in_place::Local::capture(self, pane, cx)
        } else {
            None
        };
        match inspect(self, name, a, identity, entries, local.as_ref(), cx)? {
            Action::Read(v) => Ok(v),
            Action::Preview(target) => self.preview_visit(target, None, w, cx),
            Action::Forget(action) => {
                let menu = VisitMenu {
                    pane,
                    owner,
                    back,
                    entries: stack.to_vec(),
                };
                menu.forget(action, self, cx)
            }
            Action::Go(distance) => {
                let menu = VisitMenu {
                    pane,
                    owner,
                    back,
                    entries: stack.to_vec(),
                };
                if a["inPlace"] == true {
                    return Ok(menu.in_place(self, distance, cx)?.reply());
                }
                Ok(menu.choose(self, distance, w, cx).reply())
            }
        }
    }
}
