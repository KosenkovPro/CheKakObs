use super::*;
use crate::mcp_session::{check_parameters, digest_hex};
use crate::reading::find::Host;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

pub(crate) fn action<'a>(a: &'a Value, path: &str, token: &str) -> Result<&'a str, &'static str> {
    if a["path"] != path || a["token"] != token {
        return Err("Find panel changed. Refresh desktop_find");
    }
    let op = a["operation"].as_str().ok_or("Missing operation")?;
    check_parameters(
        a,
        match op {
            "search" => &["view", "query", "caseSensitive", "wholeWord"],
            "replace" | "replaceAll" => &["view", "replacement", "expectedCount"],
            _ => &["view"],
        },
    )?;
    Ok(op)
}
pub(crate) fn query(a: &Value) -> Result<&str, &'static str> {
    a["query"]
        .as_str()
        .filter(|q| !q.chars().any(char::is_control))
        .ok_or("Specify a single-line literal query")
}

impl Desk {
    pub(crate) fn mcp_find(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if self.graph.is_none()
            && let Some(link) = self.selected_link(false)
        {
            return self.link_find(link, name, a, w, cx);
        }
        if self.special_view() || self.graph.is_some() || self.mcp_dialog_open() {
            return Err("Focus a Markdown tab and close dialogs first");
        }
        let tab = self
            .tabs
            .get(self.active)
            .filter(|t| !t.opening)
            .ok_or("Note unavailable")?;
        if self.preview() {
            return self.mcp_reading_find(tab.e.entity_id(), &tab.n.path.clone(), name, a, w, cx);
        }
        self.editor_find(tab, name, a, w, cx)
    }
    pub(crate) fn editor_find(
        &self,
        tab: &Tab,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        self.find_in_buffer(tab, &tab.e, name, a, w, cx)
    }
    pub(crate) fn link_find(
        &self,
        link: &popout::linked::Linked,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        let (_, editor) = self
            .linked_input(link, cx)
            .map_err(|_| "Wait for linked view to synchronize")?;
        let tab = self.link_source(link.source).ok_or("Source unavailable")?;
        self.find_in_buffer(tab, &editor, name, a, w, cx)
    }
    fn find_in_buffer(
        &self,
        tab: &Tab,
        editor: &Entity<EditorState>,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        let linked = editor != &tab.e;
        let state = editor.read(cx);
        if state.is_composing() || tab.opening || self.mcp_dialog_open() || cx.has_active_drag() {
            return Err("Finish current operation first");
        }
        let session = state.search_session();
        if !session.open {
            return Err("Open find-in-note first");
        }
        let path = &tab.n.path;
        let src = state.value();
        let matcher = &session.matcher;
        let current = matcher.current();
        let ranges = matcher.matched_ranges();
        let total = ranges.len();
        let sensitive = !session.case_insensitive;
        let whole = session.is_whole_word();
        let writable = !linked
            && state.is_replaceable()
            && tab.conflict.is_none()
            && !self
                .pending_save
                .as_ref()
                .is_some_and(|s| s.contains(editor.entity_id()));
        let token = digest_hex(
            &json!([
                format!(
                    "{:?}/{:?}",
                    editor.entity_id(),
                    w.window_handle().window_id()
                ),
                a.get("view"),
                path,
                tab.n.rev,
                digest_hex(&src),
                session.query,
                sensitive,
                whole,
                current,
                total,
                state.search_activation_revision()
            ])
            .to_string(),
        );
        if name == "desktop_find" {
            let range = current.and_then(|i| ranges.get(i));
            return Ok(
                json!({"path":path,"token":token,"mode":"editor","linked":linked,"query":session.query,"caseSensitive":sensitive,"wholeWord":whole,"replaceable":writable,"total":total,"current":current.map(|i|i+1),"start":range.map(|r|state.text().byte_to_char_idx(r.start)),"end":range.map(|r|state.text().byte_to_char_idx(r.end))}),
            );
        }
        let op = action(a, path, &token)?;
        match op {
            "search" => {
                let text = query(a)?;
                editor.update(cx, |field, cx| {
                    field.set_search_options(
                        text.to_owned(),
                        !a["caseSensitive"].as_bool().unwrap_or(sensitive),
                        a["wholeWord"].as_bool().unwrap_or(whole),
                        cx,
                    );
                });
            }
            "reveal" => {
                if total == 0 {
                    return Err("No matches");
                }
                editor.update(cx, |field, cx| {
                    field.reveal_current_search_match(cx);
                });
            }
            "next" | "previous" => {
                if total == 0 {
                    return Err("No matches");
                }
                editor.update(cx, |field, cx| {
                    if op == "next" {
                        field.next_search_match(cx)
                    } else {
                        field.previous_search_match(cx)
                    }
                });
            }
            "close" => editor.update(cx, |field, cx| {
                field.close_search(cx);
                field.focus(w, cx);
            }),
            "replace" | "replaceAll" => {
                if !writable
                    || self.v.changed(path, &tab.n.rev)
                    || a["expectedCount"].as_u64() != Some(total as u64)
                {
                    return Err("Locked editor, changed disk revision or unexpected match count");
                }
                let replacement = a["replacement"].as_str().ok_or("Specify replacement")?;
                let index = current.ok_or("No matches")?;
                let hits = if op == "replace" {
                    &ranges[index..=index]
                } else {
                    ranges.as_slice()
                };
                let (range, text) = vault::proposal::replace_hits(&src, hits, replacement)
                    .map_err(
                        |_| "Check YAML, replacement size, unchanged text and control characters",
                    )?;
                let resume = if op == "replace" {
                    range.start + text.len()
                } else {
                    0
                };
                if !editor.update(cx, |field, cx| {
                    if !field.replace_exact_edit(range, text, w, cx) {
                        return false;
                    }
                    field.reveal_search_from(resume, cx);
                    true
                }) {
                    return Err("Editor rejected replacement");
                }
                w.refresh();
                return Ok(json!({"replaced":hits.len()}));
            }
            _ => return Err("Unknown find operation"),
        }
        w.refresh();
        Ok(json!({"dispatched":true}))
    }
}
