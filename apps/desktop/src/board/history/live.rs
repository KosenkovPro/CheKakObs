use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

impl View {
    pub(in crate::board) fn live_history(&self, enabled: bool, cx: &App) -> Value {
        let mut state = json!({
            "open": self.history.is_some(),
            "canOpen": enabled && self.mcp_idle(),
            "canUndo": !self.read_only && self.mcp_idle() && self.steps.available(false),
            "canRedo": !self.read_only && self.mcp_idle() && self.steps.available(true),
        });
        if let Some(h) = &self.history {
            let input = h.filter.as_ref().map(|q| q.read(cx));
            let query = input.map(|q| q.value().to_string()).unwrap_or_default();
            let comparing = h.plan.is_some();
            let listing = !h.loading && !comparing && h.direction.is_none();
            let rows = h
                .visible
                .iter()
                .skip(h.start)
                .take(ROWS)
                .filter(|_| listing)
                .map(|&i| json!({"snapshotId":h.rows[i].0.id(),"label":h.rows[i].1,"originPath":h.rows[i].0.origin()}))
                .collect::<Vec<_>>();
            let pages = h
                .plan
                .as_ref()
                .map(|p| p.report().len().div_ceil(PAGE))
                .unwrap_or_else(|| h.visible.len().div_ceil(ROWS));
            let page = if comparing { h.page } else { h.start / ROWS };
            state = json!({
                "open":true,"loading":h.loading,"error":h.error,"reviewed":h.reviewed,
                "mode":match h.direction { None=>"restore",Some(true)=>"redo",Some(false)=>"undo" },
                "comparing":comparing,"snapshotId":h.snapshot_id,
                "summary":h.plan.as_ref().map(|plan| plan.summary()),
                "reportLanguage":h.plan.as_ref().map(|plan| plan.language().key()),"page":page,"pages":pages,
                "canBack":comparing && h.direction.is_none(),"filter":query.chars().take(256).collect::<String>(),
                "filterTruncated":query.chars().nth(256).is_some(),"composing":input.is_some_and(|q|q.is_composing()),
                "canFilter":listing && !h.rows.is_empty(),"total":h.rows.len(),"matches":h.visible.len(),"items":rows,
            });
        }
        let token = mcp_session::digest_hex(
            &json!([
                super::super::mcp::traversal_token(self),
                enabled,
                self.read_only,
                self.external,
                self.history.as_ref().map(|h| h.session),
                state
            ])
            .to_string(),
        );
        state["token"] = json!(token);
        state
    }

    pub(in crate::board) fn history_report_page(
        &self,
        a: &Value,
        enabled: bool,
        cx: &App,
    ) -> Reply {
        mcp_session::check_parameters(a, &["historyToken"])?;
        if a["revision"] != self.data.file_revision()
            || a["historyToken"] != self.live_history(enabled, cx)["token"]
        {
            return Err("Refresh desktop_canvas historyDialog");
        }
        let h = self.history.as_ref().ok_or("History closed")?;
        let p = h.plan.as_ref().ok_or("No comparison available")?;
        Ok(
            json!({"page":h.page,"pages":p.report().len().div_ceil(PAGE),
            "impact":p.impact(),"summary":p.summary(),"reportLanguage":p.language().key(),"report":report_page(p.report(),h.page),"snapshotId":h.snapshot_id}),
        )
    }
}

impl Desk {
    pub(in crate::board) fn control_canvas_history(
        &mut self,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let v = self.board.as_ref().ok_or("Focus the Canvas")?;
        let enabled = self.workspace.recovery_enabled;
        let state = v.live_history(enabled, cx);
        if a["path"] != v.path
            || a["revision"] != v.data.file_revision()
            || a["token"] != state["token"]
            || self.move_progress.is_some()
            || state["composing"] == true
        {
            return Err("Canvas history busy or changed. Refresh desktop_canvas historyDialog");
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        mcp_session::check_parameters(
            a,
            match op {
                "historyFilter" => &["filter"],
                "historyCompare" => &["snapshotId"],
                _ => &[],
            },
        )?;
        let action = match op {
            "historyOpen" if state["canOpen"] == true => Action::Open,
            "historyUndo" if state["canUndo"] == true => Action::Step(false),
            "historyRedo" if state["canRedo"] == true => Action::Step(true),
            "historyClose" if v.history.is_some() => Action::Close,
            _ if v.history.is_none() || state["loading"] == true => {
                return Err("Open history and wait for loading");
            }
            "historyBack" if state["canBack"] == true => Action::Back,
            "historyPrevious" if state["page"].as_u64().unwrap_or(0) > 0 => Action::Previous,
            "historyNext"
                if state["page"].as_u64().unwrap_or(0) + 1
                    < state["pages"].as_u64().unwrap_or(0) =>
            {
                Action::Next
            }
            "historyCompare" if state["canFilter"] == true => {
                let h = v.history.as_ref().ok_or("History closed")?;
                let row = h
                    .visible
                    .iter()
                    .enumerate()
                    .skip(h.start)
                    .take(ROWS)
                    .find(|&(_, &i)| a["snapshotId"] == h.rows[i].0.id())
                    .ok_or("Choose a visible snapshotId")?;
                Action::Choose(row.0)
            }
            "historyFilter" if state["canFilter"] == true => {
                let text = a["filter"]
                    .as_str()
                    .filter(|s| s.chars().count() <= 256 && !s.contains(['\r', '\n']))
                    .ok_or("Expected a single-line filter")?
                    .to_owned();
                let input = v
                    .history
                    .as_ref()
                    .and_then(|h| h.filter.clone())
                    .ok_or("No filter")?;
                input.update(cx, |field, cx| field.set_value(text, w, cx));
                let h = self
                    .board
                    .as_mut()
                    .and_then(|v| v.history.as_mut())
                    .ok_or("History closed")?;
                h.refilter(&input.read(cx).value());
                cx.notify();
                return Ok(json!({"dispatched":true}));
            }
            _ => return Err("Unavailable history action"),
        };
        self.canvas_history_action(action, w, cx);
        Ok(json!({"dispatched":true}))
    }
}
