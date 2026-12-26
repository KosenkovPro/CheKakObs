use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Tag panel changed. Refresh desktop_tags.";
const INVALID: &str = "Unavailable tag operation or row";

pub(crate) enum TagResult {
    Reply(Value),
    Search(String, bool),
}

impl Desk {
    pub(crate) fn mcp_tags(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let term = self.q.read(cx).value();
        match self.dispatch_tags(None, &term, name, a, w, cx)? {
            TagResult::Reply(value) => Ok(value),
            TagResult::Search(tag, toggle) => {
                self.select_tag(&tag, toggle, w, cx);
                Ok(json!({"dispatched":true,"tag":tag}))
            }
        }
    }

    pub(crate) fn dispatch_tags(
        &mut self,
        window: Option<WindowId>,
        term: &str,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<TagResult, &'static str> {
        let panel = self
            .tags
            .as_ref()
            .ok_or("Open Tags with desktop_execute tags")?;
        let p = panel
            .view(window)
            .filter(|v| self.tag_current(window, &v.stamp))
            .ok_or("Show Tags in the requested window")?;
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let total = p.rows.len().min(p.limit);
        let token = digest_hex(
            &json!([
                p.epoch,
                p.limit,
                panel.loading,
                term,
                self.workspace.search_enabled,
                a["view"]
            ])
            .to_string(),
        );
        if (name != "desktop_tags"
            || offset > 0
            || a.get("itemOffset").is_some()
            || a.get("token").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        if name == "desktop_tags" {
            if offset > total {
                return Err(STALE);
            }
            let selected = selected_tags(term);
            let rows=(offset..total.min(offset+limit)).map(|i|{
                let r=&p.rows[i];
                json!({"index":i,"name":r.name,"depth":r.depth,"count":r.count,"branch":r.branch,
                "collapsed":r.branch&&p.collapsed.contains(&r.key),"selected":selected.contains(&r.key)})
            });
            let (items, next) = record_page(a, offset, total, rows)?;
            return Ok(TagResult::Reply(json!({
                "token":token,"loading":panel.loading,"skippedFiles":panel.catalog.skipped,"tree":p.tree,"filter":(p.filter.query.len()<=8192).then_some(&p.filter.query),
                "sort":if p.frequency{"count"}else{"name"},"descending":p.frequency!=p.reverse,
                "searchEnabled":self.workspace.search_enabled,"query":(term.len()<=8192).then_some(term),
                "items":items,"total":total,"more":total<p.rows.len(),"unfoldedRows":p.rows.len(),"nextOffset":next
            })));
        }
        if self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag() {
            return Err("Finish current operation first");
        }
        let op = a["operation"].as_str().ok_or(INVALID)?;
        let indexed = matches!(op, "branch" | "search" | "toggle");
        check_parameters(
            a,
            if op == "filter" {
                &["view", "query"]
            } else if indexed {
                &["view", "index"]
            } else {
                &["view"]
            },
        )?;
        if panel.loading && (indexed || matches!(op, "fold" | "expand" | "more" | "refresh")) {
            return Err("Wait for tag scan");
        }
        if p.filter.input.as_ref().is_some_and(|q| {
            q.read(cx).is_composing() || q.read(cx).value().as_ref() != p.filter.query
        }) {
            return Err("Finish tag filter input first");
        }
        if op == "filter" {
            let q = p.filter.input.as_ref().ok_or(STALE)?.clone();
            let text = a["query"]
                .as_str()
                .filter(|s| vault::WindowPanel::filter_valid(s))
                .ok_or(INVALID)?;
            q.update(cx, |q, cx| q.set_value(text.to_owned(), w, cx));
            self.apply_tag_filter(window, &q, cx);
            return Ok(TagResult::Reply(json!({"operation":op,"dispatched":true})));
        }
        let row = || {
            a["index"]
                .as_u64()
                .map(|n| n as usize)
                .filter(|i| *i < total)
                .and_then(|i| p.rows.get(i))
                .ok_or(INVALID)
        };
        let tool = match op {
            "tree" => Tool::Tree,
            "sort" => Tool::Sort,
            "reverse" => Tool::Reverse,
            "expand" if p.tree => Tool::Expand,
            "fold" if p.tree => Tool::Fold,
            "more" if total < p.rows.len() => Tool::More,
            "refresh" => Tool::Refresh,
            "branch" if row()?.branch => Tool::Branch(row()?.key.clone()),
            "search" | "toggle" if self.workspace.search_enabled => {
                return Ok(TagResult::Search(row()?.name.clone(), op == "toggle"));
            }
            _ => return Err(INVALID),
        };
        let stamp = p.stamp.clone();
        self.tag_tool(window, &stamp, tool, cx);
        Ok(TagResult::Reply(json!({"operation":op,"dispatched":true})))
    }
}
