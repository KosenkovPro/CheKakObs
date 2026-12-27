use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

pub(crate) struct Snapshot {
    pub mode: &'static str,
    pub identity: String,
    pub query: String,
    pub page: usize,
    pub more: bool,
    pub busy: bool,
    pub error: String,
    pub destination: Option<String>,
    pub rows: Vec<Value>,
    pub selected: Option<usize>,
    pub selected_page: Option<&'static str>,
    pub actions: Vec<&'static str>,
}

pub(crate) fn row(d: &Desk, path: &str, label: &str, recent: bool) -> Value {
    json!({"path":path,"label":label,"recent":recent,"note":d.v.contains_note(path)})
}

impl Snapshot {
    pub(crate) fn handle(
        &self,
        d: &Desk,
        name: &str,
        a: &Value,
    ) -> Result<Option<Value>, &'static str> {
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let write = name == "desktop_quick_control";
        let token = digest_hex(
            &json!([
                self.mode,
                self.identity,
                format!("{:p}", Arc::as_ptr(&d.window_epoch)),
                self.error,
                a["view"],
                self.query,
                self.page,
                self.more,
                self.rows,
                self.selected,
                self.selected_page,
                self.destination,
                self.actions,
                self.busy,
                d.recent_documents,
                d.workspace.new_note_folder
            ])
            .to_string(),
        );
        if (write || offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err("Quick results changed. Refresh desktop_quick.");
        }
        if !write {
            let total = self.rows.len();
            if offset > total {
                return Err("Invalid offset");
            }
            let (items, next) = record_page(
                a,
                offset,
                total,
                self.rows.iter().skip(offset).take(limit).cloned(),
            )?;
            return Ok(Some(
                json!({"mode":self.mode,"query":self.query,"page":self.page,"more":self.more,
                "pending":self.busy,"error":self.error,"noteDestination":self.destination,"token":token,
                "selectedIndex":self.selected,"selectedPageAction":self.selected_page,
                "actions":self.actions,"items":items,"total":total,"nextOffset":next}),
            ));
        }
        if self.busy || d.move_progress.is_some() || d.recovery_in_progress() || d.review.is_some()
        {
            return Err("Finish input or wait for quick results");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        if !self.actions.contains(&op) {
            return Err("Unavailable quick action");
        }
        if matches!(
            op,
            "select" | "open" | "tab" | "right" | "forget" | "create"
        ) != a.get("path").is_some()
            || (op == "filter") != a.get("query").is_some()
        {
            return Err("Unexpected or missing quick action argument");
        }
        if op == "filter"
            && a["query"]
                .as_str()
                .is_none_or(|s| s.chars().any(char::is_control))
        {
            return Err("Use a single-line query");
        }
        if op == "create" {
            if self.destination.is_none() || self.destination.as_deref() != a["path"].as_str() {
                return Err("Confirm exact noteDestination");
            }
        } else if let Some(path) = a.get("path") {
            let hit = self
                .rows
                .iter()
                .find(|r| r["path"] == *path)
                .ok_or("Path is not a displayed result")?;
            if (op == "forget" && hit["recent"] != true) || (op == "right" && hit["note"] != true) {
                return Err("Action unavailable for this row");
            }
        }
        Ok(None)
    }
}

pub(crate) fn target(op: &str) -> QuickTarget {
    match op {
        "tab" => QuickTarget::Tab,
        "right" => QuickTarget::Right,
        _ => QuickTarget::Current,
    }
}

impl Desk {
    pub(crate) fn mcp_quick(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let home = self.picker.is_none();
        let mut state = if let Some(p) = &self.picker {
            if !matches!(p.mode, Mode::Quick) || !self.workspace.quick_switcher {
                return Err("Open Quick Switcher first");
            }
            let input = p.input.read(cx);
            let query = input.value().to_string();
            let busy = p.pending
                || input.is_composing()
                || query != p.query
                || !p.context.as_ref().is_some_and(|c| c.current(self));
            let more = p
                .rows
                .iter()
                .any(|(_, cmd)| matches!(cmd,Cmd::Page(n) if *n>p.offset));
            let rows = p
                .rows
                .iter()
                .filter_map(|(label, cmd)| match cmd {
                    Cmd::Open(path) => Some(row(self, path, label, p.recent.contains(path))),
                    _ => None,
                })
                .collect();
            let destination = (!self.workspace.quick_existing_only)
                .then(|| {
                    self.v
                        .new_note_path(
                            &query,
                            &self.workspace.new_note_folder,
                            self.note_origin().as_deref(),
                        )
                        .ok()
                })
                .flatten();
            Snapshot {
                mode: "mainQuick",
                identity: format!("{:?}", p.input.entity_id()),
                query,
                page: p.offset / 200 + 1,
                more,
                busy,
                error: p.error.clone(),
                destination,
                selected: p.rows.get(p.index).and_then(|(_, cmd)| match cmd {
                    Cmd::Open(_) => Some(p.index - usize::from(p.offset > 0)),
                    _ => None,
                }),
                selected_page: p.rows.get(p.index).and_then(|(_, cmd)| match cmd {
                    Cmd::Page(to) => Some(if *to > p.offset {
                        "nextPage"
                    } else {
                        "previousPage"
                    }),
                    _ => None,
                }),
                rows,
                actions: vec!["filter", "dismiss", "open", "tab", "right"],
            }
        } else {
            if self.mcp_dialog_open()
                || self.v.name().is_none()
                || self.selected_link(false).is_some()
                || (self.empty_index().is_none()
                    && (!self.tabs.is_empty() || self.special_view() || self.graph.is_some()))
            {
                return Err("Select a blank tab or open Quick Switcher");
            }
            let mut actions = vec!["open", "tab", "right", "new"];
            if self.module_available(&Cmd::Quick) {
                actions.push("quick");
            }
            if self.module_available(&Cmd::SearchPane) {
                actions.push("search");
            }
            let rows = self
                .recent_documents
                .iter()
                .filter(|p| self.v.contains_note(p))
                .take(5)
                .map(|p| row(self, p, &quick_label(p, None, true), true))
                .collect();
            Snapshot {
                mode: "mainStart",
                identity: format!("{:?}-{:?}", self.empty_index(), cx.entity_id()),
                query: String::new(),
                page: 1,
                more: false,
                busy: false,
                error: String::new(),
                destination: None,
                rows,
                selected: None,
                selected_page: None,
                actions,
            }
        };
        state.complete(self);
        if let Some(reply) = state.handle(self, name, a)? {
            return Ok(reply);
        }
        let op = a["operation"].as_str().unwrap();
        let path = a["path"].as_str().unwrap_or_default();
        if let Some(p) = self.picker.as_mut() {
            p.cancel_enter();
        }
        match op {
            "quick" => self.action(Cmd::Quick, w, cx),
            "search" => self.action(Cmd::SearchPane, w, cx),
            "new" => self.action(Cmd::New, w, cx),
            "open" | "tab" | "right" if home => self.open_start_recent(path, target(op), w, cx),
            "select" | "open" | "tab" | "right" => {
                let i = self
                    .picker
                    .as_ref()
                    .and_then(|p| {
                        p.rows
                            .iter()
                            .position(|(_, cmd)| matches!(cmd,Cmd::Open(v) if v==path))
                    })
                    .ok_or("Result changed")?;
                if op == "select" {
                    self.picker.as_mut().unwrap().select_row(i);
                } else {
                    self.choose_with_tab(i, target(op), w, cx);
                }
            }
            "nextPage" | "previousPage" => {
                let page = if op == "nextPage" {
                    state.page
                } else {
                    state.page - 2
                };
                self.filter_picker(state.query, page * 200, cx);
            }
            "filter" => {
                let query = a["query"].as_str().unwrap().to_owned();
                self.picker
                    .as_ref()
                    .unwrap()
                    .input
                    .clone()
                    .update(cx, |field, cx| field.set_value(query.clone(), w, cx));
                self.filter_picker(query, 0, cx);
            }
            "create" => self.create_from_picker(w, cx),
            "dismiss" => self.dismiss_picker(w, cx),
            "forget" | "clearRecent" => self.forget_documents((op == "forget").then_some(path), cx),
            _ => return Err("Unknown quick action"),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
impl Snapshot {
    pub(crate) fn complete(&mut self, d: &Desk) {
        if self.destination.is_some() {
            self.actions.push("create");
        }
        if self.more {
            self.actions.push("nextPage");
        }
        if self.page > 1 {
            self.actions.push("previousPage");
        }
        if self.rows.iter().any(|r| r["recent"] == true) {
            self.actions.push("forget");
        }
        let has_notes = self.rows.iter().any(|r| r["note"] == true);
        let has_rows = !self.rows.is_empty();
        if has_rows && self.mode != "mainStart" {
            self.actions.push("select");
        }
        self.actions.retain(|op| match *op {
            "right" => has_notes,
            "open" | "tab" => has_rows,
            _ => true,
        });
        if !d.recent_documents.is_empty() && (self.mode != "mainStart" || has_rows) {
            self.actions.push("clearRecent");
        }
    }
}
