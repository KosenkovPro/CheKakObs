use super::*;
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

const STALE: &str = "Search changed. Refresh desktop_search.";
const INVALID: &str = "Unavailable search action or arguments";

pub(crate) struct Surface<'a> {
    pub query: &'a str,
    pub editor: Option<Entity<EditorState>>,
    pub selection: std::ops::Range<usize>,
    pub visible: bool,
    pub menu: Option<Menu>,
    pub menu_cursor: &'a MenuCursor,
    pub suggestions: &'a Suggestions,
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
    Menu(Option<Menu>),
    SelectText(std::ops::Range<usize>),
    InsertOperator(Operator),
    MenuSelect(usize, Action),
    Suggest(Option<(usize, Suggestion)>),
    RunSuggestion(Suggestion),
    Bookmark,
    Copy(String),
    Fold(String),
    Turn(usize, usize, bool),
    Select(usize),
    Preview(String, Option<u32>),
    Open(usize, String, Option<vault::SearchHit>, SearchOpen),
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
        let menu = match self.menu.filter(|_| self.visible) {
            Some(Menu::Sort) => "sort",
            Some(Menu::Operators) => "operators",
            Some(Menu::Options) => "options",
            Some(Menu::Copy) => "copy",
            None => "closed",
        };
        let menu_items = self.menu.filter(|_| self.visible).map(|menu| {
            let complete = data.is_some_and(|r| !r.paths.is_empty() && r.paths.len() == r.files);
            d.search_menu_items(self.query, self.case, menu, complete)
        }).unwrap_or_default();
        let menu_index = self.menu_cursor.index(&menu_items);
        let entries = menu_items.iter().enumerate().map(|(index, (label, checked, action))| {
            let control = match action {
                Action::Operator(operator) => json!({"operation":"insertOperator","operator":operator.id}),
                Action::Order(order) => json!({"operation":"order","order":order}),
                Action::Toggle(Menu::Copy) => json!({"operation":"menu","menu":"copy"}),
                Action::Bookmark => json!({"operation":"bookmark"}),
                Action::Explain => json!({"operation":"explain","enabled":!*checked}),
                Action::Collapse => json!({"operation":"foldAll","enabled":!*checked}),
                Action::More => json!({"operation":"extended","enabled":!*checked}),
                Action::History => json!({"operation":"history","enabled":!*checked}),
                Action::Forget => json!({"operation":"forget","requiresReview":true}),
                Action::Copy(format) => json!({"operation":"copy","format":format.id()}),
                Action::CopyQuery => json!({"operation":"copyQuery"}),
                Action::CopyUri(obsidian) => json!({"operation":if *obsidian {"copyObsidianUri"} else {"copyUri"}}),
                _ => Value::Null,
            };
            json!({"index":index,"label":label,"checked":checked,"control":control})
        }).collect::<Vec<_>>();
        let suggestions = if self.visible && self.menu.is_none() && self.query.is_empty() {
            d.search_suggestion_rows()
        } else {
            Vec::new()
        };
        let suggestion_index = self.suggestions.index(&suggestions);
        let suggestion_keys = suggestions.iter().map(|s| (&s.term, s.case, &s.title)).collect::<Vec<_>>();
        let token = digest_hex(
            &json!([
                format!("{:?}", self.identity),
                a["view"],
                self.generation,
                self.query,
                self.selection,
                self.case,
                self.start,
                state,
                self.selected,
                menu,
                menu_index,
                suggestion_index,
                suggestion_keys,
                entries,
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
            let mut out = json!({"state":state,"menu":menu,"menuIndex":menu_index,"menuItems":entries,"token":token,"caseSensitive":self.case,"query":(self.query.len()<=16384).then_some(self.query),
                "page":self.start/self.page_size,"pageSize":self.page_size,"order":p.order,"extended":p.extended,"explain":p.explain,
                "collapsed":p.collapsed,"historyEnabled":!p.history_off,"section":section});
            out["selection"] = json!(self.selection);
            out["suggestionIndex"] = json!(suggestion_index);
            let (total, (items, next)) = if section == "editor" {
                let item = self.editor.as_ref().and_then(|editor| {
                    let selection = selected_query(editor,false,cx)?;
                    let literal = selected_query(editor,true,cx).map(|s|s.query);
                    Some(json!({"query":selection.query,"literalQuery":literal,
                        "selectionToken":selection.token,"count":selection.count}))
                });
                let n = usize::from(item.is_some());
                (n, record_page(a,offset,n,item.into_iter().skip(offset).take(limit))?)
            } else if section == "suggestions" {
                let n = suggestions.len();
                let records = suggestions.iter().enumerate().skip(offset).take(limit).map(|(index, item)| {
                    json!({"index":index,"query":item.term,"title":item.title,
                        "source":if item.case.is_some() {"bookmark"} else {"recent"},
                        "caseSensitive":item.case.unwrap_or(self.case)})
                });
                (n, record_page(a, offset, n, records)?)
            } else if section == "uris" {
                if !ready {
                    return Err("Wait for a visible search");
                }
                let records = [false, true].into_iter().map(|obsidian| {
                    let uri = d.v.search_uri(self.query, self.case, obsidian)
                        .map_err(|_| "Expected a valid single-line search within 4096 bytes")?;
                    Ok::<_, &'static str>(json!({
                        "scheme":if obsidian { "obsidian" } else { "chekakobs" },
                        "uri":uri
                    }))
                }).collect::<Result<Vec<_>, _>>()?;
                (2, record_page(a, offset, 2, records.into_iter().skip(offset).take(limit))?)
            } else if section == "recent" {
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
                let explanation=r.explanation_in(d.appearance.language);
                out["explanation"] = json!((explanation.len() <= 16384).then_some(explanation));
                out["selected"] = json!(self.selected);
                match section {
                    "groups" => {
                        let n = r.groups.len();
                        let mut first = 0;
                        let records=r.groups.iter().map(|g|{
                            let closed=(self.closed)(&g.path);
                            let choice=first;
                            first+=group_rows(g,closed);
                            json!({"path":g.path,"canPreview":d.workspace.page_preview && d.previewable_file(&g.path),"count":g.count,"folded":closed,"firstChoice":choice,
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
            "open" | "duplicate" | "right" | "down" | "select" | "preview" => &["hit"],
            "fromSelection" => &["selectionToken","literal"],
            "selectText" => &["start","end"],
            "insertOperator" => &["operator"],
            "menu" => &["menu"],
            "menuSelect" | "selectSuggestion" | "runSuggestion" => &["index"],
            "clearSuggestion" => &[],
            "copy" => &["wiki", "format"],
            "copyQuery" | "copyUri" | "copyObsidianUri" | "bookmark" | "refresh" | "show" | "hide" => &[],
            _ => return Err(INVALID),
        };
        let mut allowed = vec!["view"];
        allowed.extend_from_slice(args);
        check_parameters(a, &allowed)?;
        if a.get("path").is_some()
            != matches!(
                op,
                "fold" | "open" | "duplicate" | "right" | "down" | "select" | "preview" | "excerpts"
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
            "selectSuggestion" | "runSuggestion" => {
                let index = number(a,"index")?;
                let item = suggestions.get(index).ok_or(INVALID)?.clone();
                return Ok(if op == "runSuggestion" {
                    Step::RunSuggestion(item)
                } else {
                    Step::Suggest(Some((index,item)))
                });
            }
            "clearSuggestion" if suggestion_index.is_some() => return Ok(Step::Suggest(None)),
            "fromSelection" => {
                let editor = self.editor.as_ref().ok_or("No active editor")?;
                let selection = selected_query(editor,false,cx).ok_or("No supported editor selection")?;
                if a["selectionToken"] != selection.token {
                    return Err("Selection changed. Read desktop_search section=editor again.");
                }
                let term = if a["literal"] == true {
                    selected_query(editor,true,cx).ok_or("Selection too long for literal search")?.query
                } else {
                    selection.query
                };
                return Ok(Step::Query(term,self.case));
            }
            "selectText" if self.visible => {
                return Ok(Step::SelectText(number(a,"start")?..number(a,"end")?));
            }
            "insertOperator" if self.visible => {
                let op = Operator::ALL.iter().find(|op|a["operator"] == op.id).ok_or(INVALID)?;
                return Ok(Step::InsertOperator(*op));
            }
            "menuSelect" if self.visible => {
                let index = number(a, "index")?;
                let (_, _, action) = menu_items.get(index).ok_or(INVALID)?;
                return Ok(Step::MenuSelect(index, action.clone()));
            }
            "menu" if self.visible => {
                let next = match a["menu"].as_str() {
                    Some("closed") => None,
                    Some("options") => Some(Menu::Options),
                    Some("sort") => Some(Menu::Sort),
                    Some("operators") => Some(Menu::Operators),
                    Some("copy") if !self.query.trim().is_empty() => Some(Menu::Copy),
                    _ => return Err(INVALID),
                };
                return Ok(Step::Menu(next));
            }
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
            "copyUri" | "copyObsidianUri" if ready => {
                let text = d.v.search_uri(self.query, self.case, op == "copyObsidianUri")
                    .map_err(|_| "Expected a valid single-line search within 4096 bytes")?;
                return Ok(Step::Copy(text));
            }
            "copyQuery" if ready => {
                let text = vault::query_markdown(self.query, self.case)
                    .map_err(|_| "Expected a valid nonempty search fitting a 4096-byte query block")?;
                return Ok(Step::Copy(text));
            }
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
            let format = match (a.get("wiki"), a.get("format")) {
                (Some(value),None) => if value.as_bool().ok_or(INVALID)? {
                    vault::SearchCopy::Wiki
                } else {
                    vault::SearchCopy::Paths
                },
                (None,Some(value)) => vault::SearchCopy::ALL.into_iter()
                    .find(|f|value == f.id()).ok_or(INVALID)?,
                _ => return Err(INVALID),
            };
            return Ok(Step::Copy(r.copy_in(&d.v, format).ok_or_else(|| format.copy_error(vault::UiLanguage::En))?));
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
        if !matches!(op, "open" | "duplicate" | "right" | "down" | "select" | "preview")
            || matches!(op, "duplicate" | "right" | "down") && !d.v.contains_note(&g.path)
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
            Step::Open(choice, g.path.clone(), hit, match op {
                "duplicate" => SearchOpen::Duplicate,
                "right" | "down" => SearchOpen::Split { down: op == "down" },
                _ => SearchOpen::Current,
            })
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
            editor: if let Some(link) = self.selected_link(false) {
                link.editor()
            } else if !self.preview() {
                self.visible_note().filter(|t|!t.opening).map(|t|t.e.clone())
            } else {
                None
            },
            selection: self.q.read(cx).selected_range(),
            menu: self.search_panel.menu,
            menu_cursor: &self.search_panel.menu_cursor,
            suggestions: &self.search_panel.suggestions,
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
            Step::Suggest(choice) => {
                if let Some((index,item)) = choice {
                    self.search_panel.suggestions.select(index,item);
                } else {
                    self.search_panel.suggestions = Default::default();
                }
            }
            Step::RunSuggestion(item) => self.pick_search(Pick::Run(item),w,cx),
            Step::SelectText(range) => {
                select_text(&self.q, range,w,cx)?;
                self.search_panel.cursor.cancel();
            }
            Step::InsertOperator(op) => {
                op.insert(&self.q,w,cx)?;
                self.search_panel.cursor.cancel();
                self.search_panel.menu = None;
            }
            Step::Menu(menu) => {
                self.search_panel.menu = menu;
                self.search_panel.menu_cursor = Default::default();
                if menu.is_some() {
                    self.search_panel.cursor.cancel();
                    self.q.update(cx, |q, cx| q.focus(w, cx));
                }
            }
            Step::MenuSelect(index, action) => self.search_panel.menu_cursor.select(index, action),
            Step::Setting(action) => {
                self.search_panel.menu = None;
                return self.apply_search_setting(action, cx);
            }
            Step::Bookmark => {
                self.search_panel.menu = None;
                self.mark_search(w, cx);
                cx.notify();
            }
            Step::Copy(text) => {
                self.search_panel.menu = None;
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                cx.notify();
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
