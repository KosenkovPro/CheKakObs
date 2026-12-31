use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

impl View {
    // All consumers of the base token (including paginated history) must
    // invalidate a request when the visible search or its cursor changes.
    pub(in crate::bases) fn search_stamp(&self) -> Option<String> {
        let edit = self.edit.as_ref().filter(|e| e.search)?;
        let (kind, query, ordinal, occurrence, page) =
            if let Some((q, n, occurrence, page)) = edit.row_stamp() {
                ("rows", q, n, occurrence, page)
            } else {
                ("views", edit.view_filter.as_deref()?, 0, 0, None)
            };
        Some(crate::mcp_session::digest_hex(&format!(
            "{kind}/{:?}/{}/{ordinal}/{occurrence}/{page:?}/{query}",
            edit.input.entity_id(),
            edit.choice
        )))
    }

    pub(in crate::bases) fn search_state(&self, doc: &Document) -> Option<Value> {
        if let Some(mut rows) = self.row_search_state() {
            rows["kind"] = json!("rows");
            return Some(rows);
        }
        let edit = self.edit.as_ref()?;
        let query = edit.view_filter.as_deref()?;
        let indices = find::Query::new(query).views(doc);
        let filter = (query.chars().count() <= 256).then_some(query);
        Some(
            json!({"kind":"views","filter":filter,"filterTruncated":filter.is_none(),
            "total":indices.len(),"index":indices.get(edit.choice)}),
        )
    }

    pub(in crate::bases) fn update_search_filter(
        &mut self,
        query: &str,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        let edit = self
            .edit
            .as_mut()
            .filter(|e| e.search)
            .ok_or("Open search first")?;
        if self.external.is_some() || self.checking || edit.composing(cx) {
            return Err("Search busy or stale");
        }
        let doc = self
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base unavailable")?;
        edit.input.update(cx, |field, cx| {
            field.set_value(query.to_owned(), w, cx);
            field.focus(w, cx);
        });
        let value = edit.input.read(cx).value();
        if edit.rows.is_some() {
            edit.rows = Some(rows::Found::new(doc, &value));
        } else {
            edit.view_filter = Some(value);
        }
        edit.choice = if edit.view_filter.is_some() && query.trim().is_empty() {
            self.index
        } else {
            0
        };
        edit.scroll.scroll_to_item(edit.choice);
        cx.notify();
        Ok(())
    }
}

impl Desk {
    pub(in crate::bases) fn mcp_base_search(
        &mut self,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let action = a["searchAction"].as_str().ok_or("Choose a search action")?;
        let view = self.base.as_mut().ok_or("Focus a Base")?;
        let current = view.edit.as_ref().filter(|e| e.search);
        if current.is_some_and(|e| e.composing(cx)) {
            return Err("Finish composing first");
        }
        let opening = matches!(action, "rows" | "views");
        let picking = matches!(action, "focusResult" | "chooseResult");
        let rows = current.is_some_and(|e| e.rows.is_some());
        if a.get("filter").is_some() != opening
            || a.get("resultIndex").is_some() != picking
            || a.get("resultPath").is_some() != (picking && rows)
            || a.get("resultName").is_some() != (picking && !rows)
            || a.get("resultColumn").is_some() && !(picking && rows)
            || a.get("occurrence").is_some()
                && !(action == "focusResult" && rows && a.get("resultColumn").is_some())
        {
            return Err("Check parameters for the active search");
        }
        let done = json!({"dispatched":true});
        if View::result_action_name(action) {
            let field = current.ok_or("Open row search first")?.input.entity_id();
            return self.result_cell_action(field, action, a.get("resultByteOffset"), cx);
        }
        if action == "exportResultsCsv" {
            return view.start_csv(self.v.clone(), CsvScope::Search, cx);
        }
        if matches!(action, "copyResultsTsv" | "copyResultsMarkdown") {
            return view.copy_search_rows(&self.v, action, cx);
        }
        if action == "close" {
            current.ok_or("Search closed")?;
            self.rename_step(Step::Cancel, w, cx);
            cx.notify();
            return Ok(done);
        }
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base unavailable")?;
        if view.external.is_some()
            || view.checking
            || doc
                .file_revision()
                .is_none_or(|rev| self.v.base_changed(&view.path, rev))
        {
            return Err("Base busy or changed. Refresh first");
        }
        if opening {
            let query = a["filter"]
                .as_str()
                .filter(|s| s.chars().count() <= 256 && !s.contains(['\r', '\n']))
                .ok_or("Supply a single-line filter up to 256 characters")?;
            let want_rows = action == "rows";
            if want_rows && (view.source || doc.table.is_err()) {
                return Err("Show a rendered view first");
            }
            if current.is_some() {
                if rows != want_rows {
                    return Err("Close the current search first");
                }
            } else {
                if !view.mcp_idle() || view.interrupted_range {
                    return Err("Finish editing first");
                }
                self.rename_step(if want_rows { Step::Rows } else { Step::Search }, w, cx);
            }
            self.base
                .as_mut()
                .ok_or("Base unavailable")?
                .update_search_filter(query, w, cx)?;
            return Ok(done);
        }
        if matches!(action, "nextMatch" | "previousMatch") {
            let field = current.ok_or("Open row search first")?.input.entity_id();
            self.step_table_text(field, action == "previousMatch", w, cx)?;
            return Ok(done);
        }
        if !picking {
            return Err("Unknown search action");
        }
        let edit = current.ok_or("Open search first")?;
        let field = edit.input.entity_id();
        let number = |key: &str| {
            a[key]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("Expected zero-based index")
        };
        let index = number("resultIndex")?;
        let commit = action == "chooseResult";
        if rows {
            let column = a
                .get("resultColumn")
                .map(|_| number("resultColumn"))
                .transpose()?;
            doc.table
                .as_ref()
                .ok()
                .and_then(|t| t.rows.get(index))
                .filter(|item| a["resultPath"] == item.path)
                .ok_or("Check row index and exact path")?;
            let occurrence = a
                .get("occurrence")
                .map(|_| number("occurrence"))
                .transpose()?;
            self.pick_row_result(field, index, column, occurrence, commit, w, cx)?;
        } else {
            if !doc
                .views
                .get(index)
                .is_some_and(|name| a["resultName"] == *name)
            {
                return Err("Check view index and exact name");
            }
            self.pick_view_result(None, field, index, commit, w, cx)?;
        }
        Ok(done)
    }
}
