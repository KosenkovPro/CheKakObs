use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Search changed. Refresh desktop_search.";
const INVALID: &str = "Unavailable search action or arguments";

pub(crate) struct Surface<'a> {
    pub query: &'a str,
    pub visible: bool,
    pub generation: u64,
    pub case: bool,
    pub start: usize,
    pub page_size: usize,
    pub waiting: bool,
    pub turning: Option<usize>,
    pub rows: Option<&'a vault::Results>,
    pub selected: Option<usize>,
    pub closed: &'a dyn Fn(&str) -> bool,
    pub identity: EntityId,
}

pub(crate) enum Step {
    Reply(Value),
    Query(String, bool),
    Page(usize),
    Setting(Action),
    Bookmark,
    Copy(String),
    Fold(String),
    Turn(usize, usize, bool),
    Select(usize),
    Preview(String, Option<u32>),
    Open(usize, String, Option<vault::SearchHit>, bool),
    Show,
    Hide,
}

fn number(a: &Value, key: &str) -> Result<usize, &'static str> {
    a[key]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(INVALID)
}
fn group_rows(g: &vault::SearchGroup, closed: bool) -> usize {
    if closed { 1 } else { g.lines.len().max(1) }
}
fn excerpt(i: usize, h: &vault::SearchHit) -> Value {
    let canvas = h.canvas.as_ref().map(|m| match m {
        vault::CanvasMatch::Node(id) => json!({"node":id}),
        vault::CanvasMatch::Edge(id) => json!({"edge":id}),
    });
    json!({"hit":i,"line":h.row+1,"before":h.before,"matched":h.matched,"after":h.after,"canvas":canvas})
}

impl Surface<'_> {
    pub(crate) fn dispatch(
        &self,
        d: &Desk,
        name: &str,
        a: &Value,
        cx: &App,
    ) -> Result<Step, &'static str> {
        if !d.workspace.search_enabled {
            return Err("Enable vault search first");
        }
        let p = &d.workspace.search;
        let ready = self.visible && !self.waiting && self.turning.is_none();
        let data = self.rows.filter(|_| ready && !self.query.trim().is_empty());
        let state = if !self.visible {
            "hidden"
        } else if self.waiting {
            "loading"
        } else if self.turning.is_some() {
            "turning"
        } else if self.query.trim().is_empty() {
            "empty"
        } else if data.is_some_and(|r| r.error.is_some()) {
            "error"
        } else {
            "ready"
        };
        let signature = data.map(|r| {
            r.groups
                .iter()
                .map(|g| (&g.path, g.line_offset, g.count, (self.closed)(&g.path)))
                .collect::<Vec<_>>()
        });
        let token = digest_hex(
            &json!([
                format!("{:?}", self.identity),
                a["view"],
                self.generation,
                self.query,
                self.case,
                self.start,
                state,
                self.selected,
                signature,
                p
            ])
            .to_string(),
        );
        let offset = number(a, "offset").unwrap_or(0);
        let limit = number(a, "limit").unwrap_or(25);
        if (name != "desktop_search"
            || offset != 0
            || a.get("token").is_some()
            || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        if name == "desktop_search" {
            let section = a["section"].as_str().unwrap_or("groups");
            if (section == "hits") != a.get("path").is_some() {
                return Err(INVALID);
            }
            let mut out = json!({"state":state,"token":token,"caseSensitive":self.case,"query":(self.query.len()<=16384).then_some(self.query),
                "page":self.start/self.page_size,"pageSize":self.page_size,"order":p.order,"extended":p.extended,"explain":p.explain,
                "collapsed":p.collapsed,"historyEnabled":!p.history_off,"section":section});
            let (total, (items, next)) = if section == "recent" {
                let n = if p.history_off { 0 } else { p.recent.len() };
                let records = p
                    .recent
                    .iter()
                    .take(n)
                    .enumerate()
                    .skip(offset)
                    .take(limit)
                    .map(|(i, q)| json!({"index":i,"query":q}));
                (n, record_page(a, offset, n, records)?)
            } else if let Some(r) = data {
                out["files"] = json!(r.files);
                out["matches"] = json!(r.total);
                out["pages"] = json!(r.files.div_ceil(self.page_size));
                out["error"] = json!(r.error);
                out["explanation"] =
                    json!((r.explanation.len() <= 16384).then_some(&r.explanation));
                out["selected"] = json!(self.selected);
                match section {
                    "groups" => {
                        let n = r.groups.len();
                        let mut first = 0;
                        let records=r.groups.iter().map(|g|{
                            let closed=(self.closed)(&g.path);
                            let choice=first;
                            first+=group_rows(g,closed);
                            json!({"path":g.path,"canPreview":d.workspace.page_preview && d.v.can_preview(&g.path),"count":g.count,"folded":closed,"firstChoice":choice,
                                "pathMatches":g.path_matches,"hitStart":g.line_offset,"hitCount":g.lines.len(),"moreHits":g.more_lines})
                        }).skip(offset).take(limit);
                        (n, record_page(a, offset, n, records)?)
                    }
                    "hits" => {
                        let g = r
                            .groups
                            .iter()
                            .find(|g| a["path"] == g.path)
                            .ok_or(INVALID)?;
                        out["path"] = json!(g.path);
                        out["hitStart"] = json!(g.line_offset);
                        out["moreHits"] = json!(g.more_lines);
                        let n = g.lines.len();
                        let records = g
                            .lines
                            .iter()
                            .enumerate()
                            .skip(offset)
                            .take(limit)
                            .map(|(i, h)| excerpt(g.line_offset + i, h));
                        (n, record_page(a, offset, n, records)?)
                    }
                    "paths" => {
                        let n = r.paths.len();
                        out["complete"] = json!(n == r.files);
                        (
                            n,
                            record_page(
                                a,
                                offset,
                                n,
                                r.paths
                                    .iter()
                                    .skip(offset)
                                    .take(limit)
                                    .map(|path| json!({"path":path})),
                            )?,
                        )
                    }
                    _ => return Err(INVALID),
                }
            } else {
                (0, (vec![], None))
            };
            if offset > total {
                return Err(STALE);
            }
            out["items"] = json!(items);
            out["total"] = json!(total);
            out["nextOffset"] = json!(next);
            return Ok(Step::Reply(out));
        }
        if d.mcp_dialog_open() || d.jump_busy(cx) || cx.has_active_drag() {
            return Err("Finish current operation first");
        }
        let op = a["operation"].as_str().ok_or(INVALID)?;
        let args: &[&str] = match op {
            "search" => &["query", "caseSensitive"],
            "recent" | "forgetOne" => &["index", "query"],
            "forget" => &["reviewed"],
            "order" => &["order"],
            "explain" | "extended" | "history" | "foldAll" | "fold" => &["enabled"],
            "page" => &["page"],
            "excerpts" => &["forward"],
            "open" | "duplicate" | "select" | "preview" => &["hit"],
            "copy" => &["wiki"],
            "bookmark" | "refresh" | "show" | "hide" => &[],
            _ => return Err(INVALID),
        };
        let mut allowed = vec!["view"];
        allowed.extend_from_slice(args);
        check_parameters(a, &allowed)?;
        if a.get("path").is_some()
            != matches!(
                op,
                "fold" | "open" | "duplicate" | "select" | "preview" | "excerpts"
            )
        {
            return Err(INVALID);
        }
        let enabled = || a["enabled"].as_bool().ok_or(INVALID);
        let toggle = |old: bool, action| -> Result<Step, &'static str> {
            Ok(if old == enabled()? {
                Step::Reply(json!({"state":"unchanged"}))
            } else {
                Step::Setting(action)
            })
        };
        match op {
            "search" => {
                let q = a["query"]
                    .as_str()
                    .filter(|s| !s.contains(['\n', '\r', '\0']))
                    .ok_or(INVALID)?;
                return Ok(Step::Query(
                    q.trim().to_owned(),
                    a["caseSensitive"].as_bool().unwrap_or(self.case),
                ));
            }
            "recent" | "forgetOne" if !p.history_off => {
                let text = p
                    .recent
                    .get(number(a, "index")?)
                    .filter(|q| a["query"] == q.as_str())
                    .ok_or(STALE)?;
                return Ok(if op == "recent" {
                    Step::Query(text.clone(), self.case)
                } else {
                    Step::Setting(Action::ForgetOne(text.clone()))
                });
            }
            "forget" if a["reviewed"] == true => return Ok(Step::Setting(Action::Forget)),
            "order" => {
                return Ok(Step::Setting(Action::Order(
                    serde_json::from_value(a["order"].clone()).map_err(|_| INVALID)?,
                )));
            }
            "extended" => return toggle(p.extended, Action::More),
            "explain" => return toggle(p.explain, Action::Explain),
            "foldAll" => return Ok(Step::Setting(Action::FoldAll(enabled()?))),
            "history" => return toggle(!p.history_off, Action::History),
            "show" => return Ok(Step::Show),
            "hide" if self.visible => return Ok(Step::Hide),
            "refresh" if self.visible && !self.waiting && self.turning.is_none() => {
                return Ok(Step::Page(self.start));
            }
            "bookmark"
                if ready && d.workspace.bookmarks_enabled && !self.query.trim().is_empty() =>
            {
                return Ok(Step::Bookmark);
            }
            _ => {}
        }
        let r = data
            .filter(|r| r.error.is_none())
            .ok_or("Wait for a complete search without errors")?;
        if op == "page" {
            let start = number(a, "page")?
                .checked_mul(self.page_size)
                .filter(|n| *n < r.files)
                .ok_or(INVALID)?;
            return Ok(Step::Page(start));
        }
        if op == "copy" {
            return Ok(Step::Copy(
                r.copy_text(a["wiki"].as_bool().ok_or(INVALID)?)
                    .ok_or(INVALID)?,
            ));
        }
        let i = r
            .groups
            .iter()
            .position(|g| a["path"] == g.path)
            .ok_or(INVALID)?;
        let g = &r.groups[i];
        let closed = (self.closed)(&g.path);
        if op == "fold" && !g.lines.is_empty() {
            return Ok(if closed == enabled()? {
                Step::Reply(json!({"state":"unchanged"}))
            } else {
                Step::Fold(g.path.clone())
            });
        }
        if op == "excerpts" && !closed {
            let forward = a["forward"].as_bool().ok_or(INVALID)?;
            let available = if forward {
                g.more_lines
            } else {
                g.line_offset != 0
            };
            if available {
                return Ok(Step::Turn(i, g.line_offset, forward));
            }
        }
        if !matches!(op, "open" | "duplicate" | "select" | "preview")
            || op == "duplicate" && !d.v.contains_note(&g.path)
        {
            return Err(INVALID);
        }
        let mut choice = r.groups[..i]
            .iter()
            .map(|group| group_rows(group, (self.closed)(&group.path)))
            .sum::<usize>();
        let hit = if a.get("hit").is_some() {
            if closed {
                return Err("Expand this group before selecting a match");
            }
            let j = number(a, "hit")?
                .checked_sub(g.line_offset)
                .ok_or(INVALID)?;
            let h = g.lines.get(j).ok_or(INVALID)?;
            choice += j;
            Some(h.clone())
        } else {
            None
        };
        Ok(if op == "select" {
            Step::Select(choice)
        } else if op == "preview" {
            Step::Preview(g.path.clone(), hit.map(|h| h.row))
        } else {
            Step::Open(choice, g.path.clone(), hit, op == "duplicate")
        })
    }
}
impl Desk {
    pub(crate) fn apply_search_setting(&mut self, action: Action, cx: &mut Context<Self>) -> Reply {
        let saved = if matches!(
            action,
            Action::History | Action::Forget | Action::ForgetOne(_)
        ) {
            self.change_search_history(action)
        } else {
            self.search_display(action, cx)
        };
        cx.notify();
        Ok(if saved {
            json!({"state":"saved"})
        } else {
            json!({"state":"error","error":self.status})
        })
    }
    pub(crate) fn mcp_search(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if self.q.read(cx).is_composing() {
            return Err("Finish search input first");
        }
        let text = self.q.read(cx).value();
        let visible = self.left && !self.bookmarks && self.main_search_visible(w, cx);
        let step = Surface {
            identity: self.q.entity_id(),
            query: text.as_ref(),
            visible,
            generation: self.query_id,
            case: self.case_sensitive,
            start: self.offset,
            page_size: 200,
            waiting: text.as_ref() != self.term
                || (!self.term.is_empty() && self.results.is_none()),
            turning: self.search_panel.cursor.turning,
            rows: self.results.as_ref(),
            selected: self.search_choice(),
            closed: &|path| self.search_closed(path),
        }
        .dispatch(self, name, a, cx)?;
        match step {
            Step::Reply(v) => return Ok(v),
            Step::Query(term, case) => {
                self.parked_query = None;
                self.left = true;
                self.bookmarks = false;
                self.search_open = true;
                if term.is_empty() {
                    self.remember_search();
                    self.search_panel = Default::default();
                } else {
                    self.poll_recent(&term, cx);
                }
                self.term = term.clone();
                self.case_sensitive = case;
                self.offset = 0;
                self.q.update(cx, |v, cx| {
                    v.set_value(term, w, cx);
                    v.focus(w, cx)
                });
                self.refresh(cx);
            }
            Step::Page(start) => {
                self.offset = start;
                self.refresh(cx)
            }
            Step::Setting(action) => return self.apply_search_setting(action, cx),
            Step::Bookmark => self.mark_search(w, cx),
            Step::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                return Ok(json!({"state":"copied"}));
            }
            Step::Show => self.action(Cmd::SearchPane, w, cx),
            Step::Hide => {
                if !self.workspace.files_enabled {
                    return Err(INVALID);
                }
                self.action(Cmd::FilesPane, w, cx)
            }
            _ if !self.search_ready(cx) => return Err(STALE),
            Step::Fold(path) => self.fold_search_file(self.query_id, &path, cx),
            Step::Turn(i, start, fwd) => self.turn_excerpts(self.query_id, i, start, fwd, cx),
            Step::Select(i) => {
                self.select_search_row(i, true).ok_or(STALE)?;
            }
            Step::Preview(path, row) => {
                return self.agent_search_preview(
                    path,
                    row,
                    crate::preview::SearchSource::Panel(self.query_id),
                    w,
                    cx,
                );
            }
            Step::Open(i, path, hit, dup) => {
                self.click_search_row(self.query_id, i, &path, hit.as_ref(), dup, w, cx)
            }
        }
        cx.notify();
        Ok(json!({"state":"dispatched"}))
    }
}
