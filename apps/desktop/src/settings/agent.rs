use super::*;
use crate::mcp_session::{check_parameters, digest_hex};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Navigation {
    pub(super) rows: Vec<Row>,
    pub(super) page: Option<usize>,
    pub(super) commands: Vec<Value>,
    pub(super) command_start: usize,
    pub(super) command_focus: Vec<FocusHandle>,
    jump: Option<Value>,
    reveal: Option<Row>,
    positioning: bool,
}
#[derive(Clone, PartialEq)]
pub(super) struct Row {
    pub(super) index: usize,
    pub(super) page: usize,
    pub(super) title: String,
    pub(super) has_control: bool,
}

fn respond(
    mut state: Value,
    rows: Vec<Value>,
    commands: &[Value],
    identity: String,
    name: &str,
    a: &Value,
) -> Result<Option<Value>, &'static str> {
    let token = digest_hex(&format!("{identity}/{state}/{rows:?}/{commands:?}"));
    let (label, items) = if a["list"] == "commands" {
        ("commandRows", commands)
    } else {
        ("standardRows", rows.as_slice())
    };
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    let read = name == "desktop_preferences";
    if offset > items.len()
        || ((!read || offset > 0 || a.get("itemOffset").is_some() || a.get("token").is_some())
            && a["token"] != token)
    {
        return Err("Refresh desktop_preferences before continuing");
    }
    if !read {
        return Ok(None);
    }
    let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
    let (page, next) = crate::mcp_session::record_page(
        a,
        offset,
        items.len(),
        items.iter().skip(offset).take(limit).cloned(),
    )?;
    state["token"] = json!(token);
    state["total"] = json!(items.len());
    state["commandCount"] = json!(commands.len());
    state["standardCount"] = json!(rows.len());
    state[label] = json!(page);
    state["nextOffset"] = json!(next);
    Ok(Some(state))
}

impl Desk {
    pub(crate) fn preferences_mcp(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if let Some(handle) = self.preferences_window {
            let mut choice = None;
            let response = handle
                .update(cx, |_, win, cx| {
                    let view = Root::read(win, cx)
                        .view()
                        .clone()
                        .downcast::<Preferences>()
                        .map_err(|_| "Settings unavailable")?;
                    view.update(cx, |panel, cx| {
                        if !Arc::ptr_eq(&panel.vault_session, &self.vault_session) {
                            return Err("Settings session expired");
                        }
                        panel.request(name, a, self, win, cx, &mut choice)
                    })
                })
                .map_err(|_| "Settings closed. Refresh desktop_preferences")??;
            // Commit in the main editor context, outside the Preferences update.
            if let Some((view, change)) = choice {
                let close = matches!(change, Setting::Family(..));
                if !self.can_change_font(cx) {
                    return Err("Finish current input or dialog first");
                }
                self.change_setting(change, w, cx)
                    .map_err(|_| "Font change rejected")?;
                let _ = handle.update(cx, |_, win, cx| {
                    view.update(cx, |panel, cx| {
                        panel.error.clear();
                        if close { panel.leave_fonts(win, cx); } else { cx.notify(); }
                    });
                });
            }
            return Ok(response);
        }
        let busy = self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag();
        let state = json!({"open":false,"pending":self.preferences_pending,"busy":busy,
            "actions":if busy {vec![]} else {vec!["open"]}});
        if let Some(result) = respond(
            state,
            vec![],
            &[],
            format!("{:?}/{:p}", cx.entity_id(), self.vault_session),
            name,
            a,
        )? {
            return Ok(result);
        }
        check_parameters(a, &[])?;
        if busy || a["operation"] != "open" {
            return Err("Settings cannot perform this action");
        }
        self.settings_window(w, cx);
        if !self.preferences_pending {
            return Err("Cannot open settings on the requested display");
        }
        Ok(json!({"pending":true}))
    }
}

const CATEGORIES: [&str; 4] = ["all", "assigned", "custom", "unassigned"];

fn same_command(a: &Value, b: &Value) -> bool {
    a["page"] == b["page"] && a["kind"] == b["kind"] && a["id"] == b["id"]
}

impl Preferences {
    pub(super) fn filter_shortcuts(
        &mut self,
        category: usize,
        chord: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.filter = category;
        self.chord_filter = chord;
        self.capture = None;
        self.transfer = None;
        self.error.clear();
        self.navigation = Default::default();
        self.body_scroll.set_offset(Point::default());
        cx.notify();
    }

    fn show_command(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.navigation.commands.get(index).cloned() else {
            return;
        };
        let Some(page) = row["page"].as_u64() else {
            return;
        };
        self.select_page(page as usize, w, cx);
        self.navigation.jump = Some(row);
    }

    pub(super) fn command_result(
        &mut self,
        mut row: Value,
        full_page: bool,
        selected: Rgba,
        cx: &Context<Self>,
    ) -> (Div, Div) {
        let index = self.navigation.commands.len();
        row["command"] = json!(index);
        if self.navigation.command_focus.len() <= index {
            self.navigation.command_focus.push(cx.focus_handle());
        }
        let container = div()
            .track_focus(&self.navigation.command_focus[index])
            .focus(move |el| el.bg(selected));
        let title = row["title"].as_str().unwrap_or_default().to_owned();
        let mut label = div().min_w_0().flex_1();
        if !full_page {
            let (ru, en) = PAGES[row["page"].as_u64().unwrap_or_default() as usize];
            let section = self.language.text(ru, en);
            label = label.child(
                div()
                    .id(("prefs-command-section", index))
                    .tab_index(0)
                    .role(Role::Button)
                    .aria_label(format!("{section} · {title}"))
                    .text_xs()
                    .cursor_pointer()
                    .hover(|d| d.underline())
                    .focus_visible(|d| d.underline())
                    .child(format!("{section} ›"))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        s.show_command(index, w, cx)
                    })),
            );
        }
        self.navigation.commands.push(row);
        (container, label.child(title))
    }

    fn focused_command(&self, w: &Window, cx: &App) -> Option<usize> {
        self.navigation
            .command_focus
            .iter()
            .position(|f| f.contains_focused(w, cx))
    }

    pub(super) fn command_child(&self, index: usize) -> Option<usize> {
        let row = self.navigation.commands.get(index)?;
        if row["page"] == 11 {
            // The palette follows standard rows, its recent commands button and hint.
            Some(self.navigation.command_start + 2 + index)
        } else {
            // Hotkeys are always the last children, after any matching special forms.
            self.body_scroll
                .children_count()
                .checked_sub(self.navigation.commands.len() - index)
        }
    }

    pub(super) fn reveal_command_focus(&self, w: &Window, cx: &App) -> bool {
        if let Some(index) = self
            .focused_command(w, cx)
            .and_then(|i| self.command_child(i))
        {
            self.body_scroll.scroll_to_item(index);
            true
        } else {
            false
        }
    }

    pub(super) fn show_result(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self
            .navigation
            .rows
            .iter()
            .find(|r| r.index == index)
            .cloned()
        {
            self.select_page(row.page, w, cx);
            self.navigation.reveal = Some(row);
        }
    }

    pub(super) fn reveal_result(&mut self, w: &mut Window, cx: &Context<Self>) {
        let row = self.navigation.reveal.take();
        let command = std::mem::take(&mut self.navigation.jump);
        if row.is_none() && command.is_none() {
            return;
        }
        self.navigation.positioning = true;
        let view = cx.weak_entity();
        w.on_next_frame(move |w, cx| {
            let _ = view.update(cx, |s, cx| {
                if !s.navigation.positioning {
                    return;
                }
                s.navigation.positioning = false;
                if !s.page_focus.is_focused(w) || !s.query.read(cx).value().is_empty() {
                    return;
                }
                let (focus, index) = if let Some(row) = row {
                    if row.page != s.page || !s.navigation.rows.contains(&row) {
                        return;
                    }
                    let Some((focus, Some(index))) = s.row_focus.get(row.index) else {
                        return;
                    };
                    (focus, *index)
                } else {
                    let Some(target) = command else { return };
                    let Some(i) = s
                        .navigation
                        .commands
                        .iter()
                        .position(|r| same_command(r, &target))
                    else {
                        return;
                    };
                    let Some(index) = s.command_child(i) else {
                        return;
                    };
                    let focus = &s.navigation.command_focus[i];
                    (focus, index)
                };
                s.body_scroll.scroll_to_item(index);
                focus.focus(w, cx);
                cx.notify();
            });
        });
    }

    fn request(
        &mut self,
        name: &str,
        a: &Value,
        desk: &Desk,
        w: &mut Window,
        cx: &mut Context<Self>,
        choice: &mut Option<font_picker::Choice>,
    ) -> Reply {
        let p = &desk.workspace;
        let query = self.query.read(cx).value().to_string();
        let pending = self.navigation.positioning
            || self.navigation.page != Some(self.page)
            || self.last_query != query.trim().to_lowercase();
        let busy = self.recovery.restoring
            || cx.has_active_drag()
            || self
                .fields
                .iter()
                .chain([&self.query, &self.font_query, &self.dictionary.input])
                .any(|f| f.read(cx).is_composing());
        let review = self.chord_filter.as_deref() == Some("")
            || self.capture.is_some()
            || self.transfer.is_some()
            || self.shortcut_import.is_some()
            || self.editor_import.is_some()
            || self.type_import.is_some()
            || self.appearance_import.is_some()
            || self.css_review.is_some() || self.css_pending.is_some()
            || self.font_slot.is_some();
        let drafts = self
            .fields
            .each_ref()
            .map(|f| f.read(cx).value().to_string());
        let dirty = self.daily_autorun != p.journal.autorun
            || self.journal_locales != date_languages(&p.journal)
            || journal_fields(&p.journal)
                .iter()
                .enumerate()
                .any(|(i, v)| drafts[i] != *v)
            || drafts[11] != p.search.excluded
            || drafts[12] != p.web_folder
            || drafts[13] != p.web_domains
            || drafts[15] != p.pair_selection.excluded
            || drafts[16] != p.canvas_folder
            || drafts[17] != p.attachment_folder
            || drafts[18] != p.new_note_folder;
        let mut actions = vec![];
        if !busy && !pending {
            actions.push("scroll");
            if !review {
                actions.extend(["focus", "search", "page", "close", "openFont"]);
                if desk.v.name().is_some() {
                    actions.push("filterHotkeys");
                    if self.dictionary.row.is_some() {
                        if self.dictionary.open {
                            actions.extend(["closeDictionary","searchDictionary","refreshDictionary"]);
                            if self.dictionary.offset > 0 { actions.push("previousWords"); }
                            if self.dictionary.offset + dictionary::PAGE < self.dictionary.count() { actions.push("nextWords"); }
                        } else {
                            actions.push("openDictionary");
                        }
                    }
                }
                if !self.navigation.commands.is_empty() {
                    actions.push("revealCommand");
                }
                if !self.navigation.rows.is_empty() {
                    actions.push("reveal")
                }
            }
        }
        let font_picker = self.font_state(desk, w, cx, !pending && !busy, &mut actions);
        let pages = PAGES.map(|(ru, en)| self.language.text(ru, en));
        let focused = self
            .row_focus
            .iter()
            .position(|(f, index)| index.is_some() && f.contains_focused(w, cx));
        let filter = if self.page == 5 && query.trim().is_empty() && desk.v.name().is_some() {
            json!({"category":CATEGORIES[self.filter],"chord":self.chord_filter,
            "usage":self.chord_filter.as_deref().filter(|chord|!chord.is_empty()).map(|key|hotkeys::usage(p,&desk.layouts,key))})
        } else {
            Value::Null
        };
        let commands = if pending {
            &[][..]
        } else {
            self.navigation.commands.as_slice()
        };
        let focused_command = self.focused_command(w, cx).filter(|i| *i < commands.len());
        let dictionary = self.dictionary.row.map(|row| json!({"row":row,"open":self.dictionary.open,
            "query":self.dictionary.input.read(cx).value().to_string(),"offset":self.dictionary.offset,
            "matches":self.dictionary.count(),"pageSize":dictionary::PAGE,"generation":self.dictionary.generation}));
        let state = json!({"open":true,"dictionary":dictionary,"fontPicker":font_picker,"hotkeyFilter":filter,"focusedCommand":focused_command,"pending":pending,"busy":busy,"review":review,"dirty":dirty,
            "actions":actions,"query":query,"pages":pages,"page":self.page,"focusedRow":focused,
            "compact":w.viewport_size().width<px(700.),"y":-f32::from(self.body_scroll.offset().y),
            "maxY":f32::from(self.body_scroll.max_offset().y)});
        let rows = if pending {
            vec![]
        } else {
            self.navigation
                .rows
                .iter()
                .map(|r| {
                    json!({
                        "row":r.index,"page":r.page,"title":r.title,"hasControl":r.has_control
                    })
                })
                .collect()
        };
        let id = format!(
            "{:?}/{drafts:?}/{:?}/{}",
            cx.entity_id(),
            self.journal_locales,
            self.daily_autorun
        );
        if let Some(result) = respond(state, rows, commands, id, name, a)? {
            return Ok(result);
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        if !actions.contains(&op) {
            return Err("Action unavailable. Finish any active review or input first");
        }
        match op {
            "openDictionary" | "closeDictionary" | "refreshDictionary" => {
                check_parameters(a, &[])?;
                self.dictionary.open = op != "closeDictionary";
                self.dictionary.generation = None;
                if op == "openDictionary" {
                    self.show_result(self.dictionary.row.ok_or("Reveal the personal dictionary row first")?,w,cx);
                }
            }
            "searchDictionary" => {
                check_parameters(a,&["query"])?;
                let q = a["query"].as_str().filter(|s|s.len()<=4096 && !s.chars().any(char::is_control))
                    .ok_or("Expected a single-line query")?;
                self.dictionary.input.update(cx,|field,cx| field.set_value(q.to_owned(),w,cx));
                self.dictionary.offset=0;
            }
            "previousWords" | "nextWords" => {
                check_parameters(a,&[])?;
                self.dictionary.page(op=="nextWords");
            }
            "openFont" | "searchFont" | "previousFonts" | "nextFonts" | "highlightFont"
            | "applyFont" | "resetFont" | "backFonts" | "appendFont" | "raiseFont" | "lowerFont" | "removeFont" => {
                *choice = self.font_action(op, a, desk, w, cx)?;
            }
            "focus" | "search" => {
                if op == "search" {
                    check_parameters(a, &["query"])?;
                    let q = a["query"]
                        .as_str()
                        .filter(|q| q.chars().count() <= 4096 && !q.chars().any(char::is_control))
                        .ok_or("Expected a single-line query")?;
                    self.navigation = Default::default();
                    self.query
                        .update(cx, |input, cx| input.set_value(q.to_owned(), w, cx));
                } else {
                    check_parameters(a, &[])?;
                }
                self.nav_scroll.set_offset(Point::default());
                self.query.update(cx, |input, cx| input.focus(w, cx));
                w.activate_window();
            }
            "page" => {
                check_parameters(a, &["page"])?;
                let page = a["page"]
                    .as_u64()
                    .filter(|v| *v < PAGES.len() as u64)
                    .ok_or("Invalid page")?;
                self.select_page(page as usize, w, cx);
            }
            "reveal" => {
                check_parameters(a, &["row"])?;
                let row = a["row"]
                    .as_u64()
                    .filter(|i| self.navigation.rows.iter().any(|r| r.index as u64 == *i))
                    .ok_or("Unknown row")?;
                self.show_result(row as usize, w, cx);
            }
            "filterHotkeys" => {
                check_parameters(a, &["category", "chord"])?;
                let (category, chord) = match (a.get("category"), a.get("chord")) {
                    (Some(category), None) => (
                        CATEGORIES
                            .iter()
                            .position(|s| category == s)
                            .ok_or("Unknown category")?,
                        None,
                    ),
                    (None, Some(key)) => (
                        0,
                        Some(
                            key.as_str()
                                .and_then(hotkeys::parse_chord)
                                .ok_or("Expected a canonical hotkey")?,
                        ),
                    ),
                    _ => return Err("Use either category or chord"),
                };
                self.select_page(5, w, cx);
                self.filter_shortcuts(category, chord, cx);
            }
            "revealCommand" => {
                check_parameters(a, &["command"])?;
                let i = a["command"]
                    .as_u64()
                    .filter(|i| *i < commands.len() as u64)
                    .ok_or("Invalid command index")?;
                self.show_command(i as usize, w, cx);
            }
            "scroll" => {
                check_parameters(a, &["y"])?;
                let y = a["y"].as_u64().ok_or("Expected vertical offset")?;
                self.body_scroll.set_offset(point(
                    px(0.),
                    -px(y as f32).min(self.body_scroll.max_offset().y),
                ));
            }
            "close" => {
                check_parameters(a, &["discardDrafts"])?;
                if dirty && a["discardDrafts"] != true {
                    return Err("Unsaved settings. Explicit discardDrafts required");
                }
                w.remove_window();
            }
            _ => return Err("Unknown navigation operation"),
        }
        cx.notify();
        Ok(json!({"accepted":true}))
    }
}
