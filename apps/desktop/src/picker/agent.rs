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
    pub creation_error: Option<String>,
    pub rows: Vec<Value>,
    pub selected: Option<usize>,
    pub selected_page: Option<&'static str>,
    pub viewport: Option<Value>,
    pub actions: Vec<&'static str>,
}

pub(crate) fn row(d: &Desk, path: &str, recent: bool, hit: Option<&vault::quick::Hit>) -> Value {
    let alias = hit.and_then(|h| h.alias.as_deref());
    let matched = hit.and_then(|h| h.matched.as_ref());
    let parts = QuickLabel::new(path, hit, recent, d.appearance.language);
    let highlight = matched.map(|m| {
        json!({
            "field":m.field,"kind":m.kind,"source":if m.field=="alias" {"alias"} else {"path"},
            "ranges":m.spans.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>()
        })
    });
    json!({"path":path,"label":parts.label(),"title":parts.title,"details":parts.details,
        "excluded":hit.map(|h|h.excluded),"alias":alias,"match":highlight,"recent":recent,"note":d.v.contains_note(path),
        "documentType":vault::quick::switcher_type(path),"revealOnly":d.v.is_other_file(path)})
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
        let filters = if self.mode == "mainStart" {
            Vec::new()
        } else {
            let path = self
                .selected
                .and_then(|i| self.rows.get(i))
                .and_then(|row| row["path"].as_str());
            super::quick::scope_choices(d, &self.query, path)
        };
        let link_preview = self
            .selected
            .and_then(|i| self.rows.get(i))
            .and_then(|row| row.get("linkPreview"));
        let token = digest_hex(
            &json!([
                self.mode,
                self.identity,
                format!("{:p}/{:p}", Arc::as_ptr(&d.window_epoch), Arc::as_ptr(&d.v)),
                self.error,
                a["view"],
                self.query,
                self.page,
                self.more,
                self.rows,
                self.selected,
                self.selected_page,
                filters,
                self.destination,
                self.creation_error,
                self.actions,
                self.busy,
                d.workspace.quick_attachments,
                d.document_pane_signature(),
                d.workspace.show_other_files,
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
            if a["list"] == "filters" {
                let total = filters.len();
                if offset > total {
                    return Err("Invalid filter offset");
                }
                let (items,next)=record_page(a,offset,total,filters.into_iter().skip(offset).take(limit)
                    .map(|(label,active,query)|json!({"label":label,"active":active,"query":query})))?;
                return Ok(Some(
                    json!({"mode":self.mode,"list":"filters","token":token,"pending":self.busy,
                    "total":total,"items":items,"nextOffset":next,"actions":self.actions}),
                ));
            }
            let total = self.rows.len();
            if offset > total {
                return Err("Invalid offset");
            }
            let scope = vault::quick::SwitcherQuery::parse(&self.query);
            // Page controls are inline in the main picker and outside the
            // scroll area in a detached window.
            let previous = self.mode == "mainQuick" && self.page > 1;
            let file_start = usize::from(previous);
            let mut viewport = self.viewport.clone();
            if let Some(v) = &mut viewport {
                v["previousPageRow"] = json!(previous.then_some(0));
                v["nextPageRow"] =
                    json!((self.mode == "mainQuick" && self.more).then_some(file_start + total));
            }
            let (items, next) = record_page(
                a,
                offset,
                total,
                self.rows
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(limit)
                    .map(|(index, item)| {
                        let mut row = item.clone();
                        if self.viewport.is_some() {
                            row["row"] = json!(file_start + index);
                        }
                        if self.mode != "mainStart"
                            && let Some(path) = row["path"].as_str()
                        {
                            let folder = scope.folder_query(path);
                            let extension = scope.extension_query(path);
                            row["folderQuery"] = json!(folder);
                            row["extensionQuery"] = json!(extension);
                        }
                        row
                    }),
            )?;
            return Ok(Some(
                json!({"mode":self.mode,"query":self.query,"folder":scope.folder,"types":scope.types,"extensions":scope.extensions,"text":scope.text,"page":self.page,"more":self.more,
                "showOtherFiles":d.workspace.show_other_files,"quickAttachments":d.workspace.quick_attachments,
                "filterCount":filters.len(),"linkPreview":link_preview,"pending":self.busy,"error":self.error,"noteDestination":self.destination,"token":token,
                "creationError":self.creation_error,"canCreate":self.destination.is_some() && !self.busy
                    && d.move_progress.is_none() && !d.recovery_in_progress() && d.review.is_none(),
                "selectedIndex":self.selected,"selectedPageAction":self.selected_page,"viewport":viewport,
                "startScroll":(self.mode=="mainStart").then(||json!({
                    "scrollY":-f32::from(d.start_scroll().offset().y),
                    "maxScrollY":f32::from(d.start_scroll().max_offset().y),
                    "height":f32::from(d.start_scroll().bounds().size.height)
                })),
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
            "select"
                | "fileMenu"
                | "open"
                | "tab"
                | "right"
                | "down"
                | "window"
                | "views"
                | "forget"
                | "create"
                | "copyRelative"
                | "copyAbsolute"
                | "revealSystem"
                | "copyLink"
                | "copyWiki"
                | "copyMarkdown"
                | "copyUri"
                | "copyObsidianUri"
        ) != a.get("path").is_some()
            || (op == "filter") != a.get("query").is_some()
            || (op == "scroll") != a.get("scrollY").is_some()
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
            if !hit["actions"]
                .as_array()
                .is_some_and(|ops| ops.iter().any(|item| item == op))
            {
                return Err("Action unavailable for this row");
            }
        }
        Ok(None)
    }
}

pub(crate) fn target(op: &str) -> QuickTarget {
    match op {
        "views" => QuickTarget::Views,
        "fileMenu" => QuickTarget::FileMenu,
        "tab" => QuickTarget::Tab,
        "right" => QuickTarget::Right,
        "down" => QuickTarget::Down,
        "window" => QuickTarget::Window,
        _ => QuickTarget::Current,
    }
}

impl Desk {
    pub(crate) fn quick_creation_status(
        &self,
        query: &str,
        origin: Option<&str>,
    ) -> (Option<String>, Option<String>) {
        if query.trim().is_empty() {
            return (None, None);
        }
        let result = self.quick_candidate(query, origin).and_then(|_| {
            self.v
                .available_note_path(query, &self.workspace.new_note_folder, origin)
        });
        match result {
            Ok(path) => (Some(path), None),
            Err(error) => (None, Some(error)),
        }
    }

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
                .filter_map(|(_, cmd)| match cmd {
                    Cmd::Open(path) => Some(row(
                        self,
                        path,
                        p.recent.contains(path),
                        p.quick_hits.get(path),
                    )),
                    _ => None,
                })
                .collect();
            let (destination, creation_error) =
                self.quick_creation_status(&query, self.note_origin().as_deref());
            Snapshot {
                mode: "mainQuick",
                viewport: Some(p.picker_viewport().describe()),
                identity: format!("{:?}", p.input.entity_id()),
                query,
                page: p.offset / 200 + 1,
                more,
                busy,
                error: p.error.clone(),
                destination,
                creation_error,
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
                actions: vec!["filter", "dismiss"],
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
            let mut actions = Vec::new();
            actions.extend(self.start_commands().map(|(_, _, op)| op));
            let rows = self
                .start_documents()
                .map(|p| row(self, p, true, None))
                .collect();
            Snapshot {
                mode: "mainStart",
                viewport: None,
                identity: format!(
                    "{:?}-{:?}-{:p}-{:p}",
                    self.empty_index(),
                    cx.entity_id(),
                    Arc::as_ptr(&self.vault_session),
                    Arc::as_ptr(&self.main_links[0].group)
                ),
                query: String::new(),
                page: 1,
                more: false,
                busy: false,
                error: String::new(),
                destination: None,
                creation_error: None,
                rows,
                selected: self.start_selection(),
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
        if let Some(action) = QuickFileAction::from_op(op, self.workspace.links.markdown) {
            return action.run(&self.v, path, cx);
        }
        match op {
            "select" | "moveUp" | "moveDown" | "pageUp" | "pageDown" | "first" | "last" if home => {
                if !self.move_start_recent(op, path, w, cx) {
                    return Err("Refresh recent files");
                }
            }
            "clearSelection" if home => self.clear_start_selection(cx),
            "scroll" if home => {
                let scroll = self.start_scroll();
                let y = a["scrollY"]
                    .as_f64()
                    .filter(|y| y.is_finite() && *y >= 0.)
                    .ok_or("Expected non-negative scrollY")?;
                let y = px(y as f32).min(scroll.max_offset().y);
                scroll.set_offset(point(px(0.), -y));
                cx.notify();
                return Ok(json!({"dispatched":true,"scrollY":f32::from(y)}));
            }
            "scroll" => {
                let p = self.picker.as_ref().ok_or("Quick Switcher closed")?;
                let y = p.picker_viewport().scroll_to(&a["scrollY"])?;
                cx.notify();
                return Ok(json!({"dispatched":true,"scrollY":y}));
            }
            "moveUp" | "moveDown" | "pageUp" | "pageDown" | "first" | "last" => {
                let p = self.picker.as_mut().ok_or("Quick Switcher closed")?;
                let index = p.picker_viewport().destination(op)?;
                p.select_row(index);
            }
            "quick" => self.action(Cmd::Quick, w, cx),
            "search" => self.action(Cmd::SearchPane, w, cx),
            "new" => {
                let mut created = None;
                self.dispatch_tracking_creation(Cmd::New, None, w, cx, &mut created);
                let path =
                    created.ok_or("Untitled note creation failed. Refresh desktop_quick.")?;
                return Ok(json!({"dispatched":true,"created":true,"path":path}));
            }
            "newCanvas" | "newBase" if home => {
                self.start_document_picker(op == "newCanvas", w, cx)?;
                return Ok(json!({"dispatched":true,"picker":"main","created":false}));
            }
            "views" => {
                self.quick_views(path, !home, w, cx)
                    .map_err(|_| "Cannot show open tabs. Refresh desktop_quick")?;
                return Ok(json!({"dispatched":true,"picker":"main"}));
            }
            "open" | "tab" | "right" | "down" | "window" | "fileMenu" if home => {
                if !self.open_start_recent(path, target(op), w, cx) {
                    return Err("Cannot open this recent file in the requested destination");
                }
            }
            "select" | "open" | "tab" | "right" | "down" | "window" => {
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
            "create" => {
                let created = self
                    .submit_creation(w, cx)
                    .ok_or("Note creation failed. Refresh desktop_quick.")?;
                return Ok(json!({"dispatched":true,"created":true,"path":created}));
            }
            "fileMenu" if !home => {
                self.show_file_menu(path.to_owned(), true, w, cx);
                if !matches!(self.picker.as_ref().map(|p| &p.mode), Some(Mode::FileMenu(menu)) if menu.path == path)
                {
                    return Err("File or quick results changed. Refresh desktop_quick");
                }
            }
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
        let has_rows = !self.rows.is_empty();
        let mut available = Vec::new();
        let counts = d.quick_tab_counts();
        for (index, row) in self.rows.iter_mut().enumerate() {
            let mut actions = vec!["select", "open"];
            if d.workspace.quick_switcher
                && matches!(
                    self.mode,
                    "mainStart" | "mainQuick" | "windowQuick" | "windowStart"
                )
            {
                actions.push("fileMenu");
            }
            if let Some(path) = row["path"].as_str() {
                let count = counts.get(path).copied().unwrap_or(0);
                actions.extend(
                    QuickFileAction::choices(d, path)
                        .into_iter()
                        .map(|(op, _, _)| op.operation()),
                );
                if count > 0
                    && let Some(query) = tab_search::TabQuery::exact_file(path)
                {
                    actions.push("views");
                    row["viewsQuery"] = json!(query);
                }
                row["openViews"] = json!(count);
            }
            if actions.contains(&"copyWiki") {
                actions.push("copyLink");
                if self.selected == Some(index)
                    && let Some(path) = row["path"].as_str()
                {
                    let preview = d.link_preview(path);
                    actions.retain(|op| {
                        !matches!(*op, "copyLink" | "copyWiki" | "copyMarkdown")
                            || preview[*op].is_string()
                    });
                    row["linkPreview"] = preview;
                }
                row["linkFormat"] = json!(if d.workspace.links.markdown {
                    "markdown"
                } else {
                    "wiki"
                });
            }
            if row["revealOnly"] != true {
                if let Some(behavior) = row["path"]
                    .as_str()
                    .and_then(|path| d.document_tab_behavior(path))
                {
                    actions.push("tab");
                    row["tabBehavior"] = json!(behavior);
                }
                actions.push("window");
            }
            if row["note"] == true
                || row["path"]
                    .as_str()
                    .is_some_and(|path| d.can_split_quick_file(path))
            {
                actions.extend(["right", "down"]);
            }
            if row["recent"] == true {
                actions.push("forget");
            }
            for &op in &actions {
                if !available.contains(&op) {
                    available.push(op);
                }
            }
            row["actions"] = json!(actions);
        }
        if self.mode == "mainStart" {
            if self.selected.is_some() {
                self.actions.push("clearSelection");
            }
            if d.start_scroll().bounds().size.height > px(0.) {
                self.actions.push("scroll");
            }
        }
        if let Some(viewport) = &self.viewport {
            if viewport["rowCount"].as_u64().unwrap_or(0) > 0 {
                self.actions
                    .extend(["moveUp", "moveDown", "pageUp", "pageDown", "first", "last"]);
            }
            if viewport["measured"] == true {
                self.actions.push("scroll");
            }
        }
        if has_rows && self.mode == "mainStart" {
            self.actions
                .extend(["moveUp", "moveDown", "pageUp", "pageDown", "first", "last"]);
        }
        self.actions.extend(available);
        if !d.recent_documents.is_empty() && (self.mode != "mainStart" || has_rows) {
            self.actions.push("clearRecent");
        }
    }
}
