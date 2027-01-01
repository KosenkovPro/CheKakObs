use super::*;
mod capture;
mod reviews;
use crate::mcp_session::{check_parameters, digest_hex};
use chekakobs_mcp::Reply;
use reviews::Pending;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Navigation {
    pub(super) rows: Vec<Row>,
    pub(super) page: Option<usize>,
    pub(super) commands: Vec<Value>,
    pub(super) command_start: usize,
    pub(super) command_focus: Vec<FocusHandle>,
    pub(super) module: Option<&'static str>,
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
    pub(super) module: Option<&'static str>,
    pub(super) command_count: crate::command_modules::CommandCounts,
}

fn respond(
    mut state: Value,
    rows: Vec<Value>,
    commands: &[Value],
    review_rows: Option<Vec<Value>>,
    identity: String,
    name: &str,
    a: &Value,
) -> Result<Option<Value>, &'static str> {
    let token = digest_hex(&format!("{identity}/{state}/{rows:?}/{commands:?}"));
    let (label, items) = if a["list"] == "review" {
        (
            "reviewRows",
            review_rows.as_deref().ok_or("No matching review")?,
        )
    } else if a["list"] == "commands" {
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
            if let Some(Pending::Journal(view, page, journal)) = choice {
                if self.picker.is_some()
                    || self.review.is_some()
                    || self.move_progress.is_some()
                    || self.recovery_in_progress()
                    || cx.has_active_drag()
                {
                    return Err("Finish the current operation first");
                }
                self.save_journal_form(page, *journal, cx).map_err(
                    |_| "Cannot save the journal form. Check paths, formats and templates",
                )?;
                let current = &self.workspace.journal;
                let _ = handle.update(cx, |_, win, cx| {
                    view.update(cx, |panel, cx| {
                        if Arc::ptr_eq(&panel.vault_session, &self.vault_session) {
                            panel.error.clear();
                            let _ = panel.load_journal_fields(page, current, None, win, cx);
                            cx.notify();
                        }
                    });
                });
                return Ok(
                    json!({"saved":true,"page":page,"settings":journal_section(page).snapshot(current)}),
                );
            }
            if let Some(Pending::Shortcut(view, edit)) = choice {
                let result = edit.apply(self, cx)?;
                let _ = handle.update(cx, |_, _, cx| {
                    view.update(cx, |panel, cx| {
                        panel.cancel_review("hotkeyCapture");
                        panel.navigation = Default::default();
                        cx.notify();
                    });
                });
                return Ok(result);
            }
            if let Some(Pending::Import(view, kind, commit)) = choice {
                let applied = commit.apply(self, w, cx)?;
                let _ = handle.update(cx, |_, win, cx| {
                    view.update(cx, |panel, cx| {
                        if kind == "editor"
                            && panel
                                .editor_import
                                .as_ref()
                                .is_some_and(|plan| plan.selected_exclusions().is_some())
                        {
                            panel.load_imported_exclusions(
                                self.workspace.search.excluded.clone(),
                                win,
                                cx,
                            );
                        }
                        panel.cancel_review(kind);
                        if kind == "hotkeys" {
                            panel.filter = 2;
                        }
                        panel.body_scroll.set_offset(Point::default());
                        cx.notify();
                    });
                });
                return Ok(json!({"applied":applied,"kind":kind}));
            }
            if let Some(Pending::Font((view, change))) = choice {
                let close = matches!(change, Setting::Family(..));
                if !self.can_change_font(cx) {
                    return Err("Finish current input or dialog first");
                }
                self.change_setting(change, w, cx)
                    .map_err(|_| "Font change rejected")?;
                let _ = handle.update(cx, |_, win, cx| {
                    view.update(cx, |panel, cx| {
                        panel.error.clear();
                        if close {
                            panel.leave_fonts(win, cx);
                        } else {
                            cx.notify();
                        }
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
            None,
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

use hotkeys::SHORTCUT_CATEGORIES as CATEGORIES;

pub(super) fn show_binding(
    handle: AnyWindowHandle,
    desk: &Desk,
    binding: &hotkeys::Binding,
    cx: &mut App,
) -> Result<(), &'static str> {
    let (_, title, _, _) =
        hotkeys::shortcut_rows(&desk.layouts, &desk.workspace, desk.appearance.language)
            .find(|(row, ..)| row == binding)
            .ok_or("Shortcut no longer available")?;
    let (kind, id) = binding.identity();
    handle
        .update(cx, |_, w, cx| {
            let view = Root::read(w, cx)
                .view()
                .clone()
                .downcast::<Preferences>()
                .map_err(|_| "Settings unavailable")?;
            view.update(cx, |panel, cx| {
                if !Arc::ptr_eq(&panel.vault_session, &desk.vault_session)
                    || panel.recovery.restoring
                    || panel.recovery.composing(cx)
                    || panel.font_slot.is_some()
                    || !panel.active_reviews(desk).is_empty()
                    || panel
                        .fields
                        .iter()
                        .chain([
                            &panel.query,
                            &panel.shortcut_query,
                            &panel.mapping_query,
                            &panel.font_query,
                            &panel.dictionary.input,
                        ])
                        .any(|f| f.read(cx).is_composing())
                {
                    return Err("Finish the current settings operation first");
                }
                panel.select_page(5, w, cx);
                panel.shortcut_text = title.clone();
                panel
                    .shortcut_query
                    .update(cx, |q, cx| q.set_value(title, w, cx));
                panel.navigation.jump = Some(json!({"page":5,"kind":kind,"id":id}));
                w.activate_window();
                cx.notify();
                Ok(())
            })
        })
        .map_err(|_| "Settings closed")?
}

fn same_command(a: &Value, b: &Value) -> bool {
    a["page"] == b["page"] && a["kind"] == b["kind"] && a["id"] == b["id"]
}

impl Preferences {
    // The outer preferences token also covers the current selection within a review.
    fn active_reviews(&self, desk: &Desk) -> Vec<Value> {
        use hotkeys::Binding;
        let mut reviews = Vec::new();
        if self.chord_filter.as_deref() == Some("") {
            reviews.push(json!({"kind":"filterCapture"}));
        }
        if let Some(token) = self.reset_review.as_ref() {
            let active = self
                .navigation
                .commands
                .iter()
                .enumerate()
                .find(|(_, r)| r["page"] == 5 && r["reviewingReset"] == true);
            let current = active.filter(|(_, r)| r["resetReview"]["resetToken"] == token.as_str());
            reviews.push(
                json!({"kind":"hotkeyReset", "command":active.map(|(i, _)| i),
                "canReassign":current.is_some(), "resetToken":current.map(|_| token)}),
            );
        }
        if self.capture.is_some() || self.transfer.is_some() {
            let binding = |b: &Binding| match b {
                Binding::Command(c) => json!({"kind":"command","id":c.id}),
                Binding::Layout(id) => json!({"kind":"layout","id":id}),
                Binding::Package(id) => json!({"kind":"extension","id":id}),
            };
            let conflict = self.transfer.as_ref().map(|plan| json!({
                "chord":plan.chord,"source":binding(&plan.source),"target":binding(&plan.target),
                "sourceToken":plan.source_token,"targetToken":plan.target_token,"owner":plan.owner,
                "current":desk.shortcut_transfer(&plan.target,&plan.chord).as_ref()==Some(plan)
            }));
            reviews.push(
                json!({"kind":"hotkeyCapture","binding":self.capture.as_ref().map(binding),
                "bindingToken":self.capture.as_ref().and_then(|b|capture::current_token(desk,b)),
                "conflict":conflict}),
            );
        }
        if let Some((_, plan)) = &self.shortcut_import {
            reviews.push(json!({"kind":"hotkeys","changes":plan.count(),"merge":plan.merge,
                "mappingRow":plan.picker,"digest":digest_hex(&format!("{}/{:?}/{:?}",plan.token,plan.selected,plan.picker))}));
        }
        if let Some(plan) = &self.editor_import {
            reviews.push(json!({"kind":plan.review_kind(),"enabledList":plan.preview.enabled_list,"changes":plan.preview.count(),"digest":plan.token(),
                "webPagesToClose":plan.web_impact(),"filesToClose":plan.file_impact()}));
        }
        if let Some(plan) = &self.type_import {
            reviews.push(json!({"kind":"propertyTypes","pageOffset":plan.offset,"pageSize":type_import::PAGE,"changes":plan.preview.count(),"digest":plan.token()}));
        }
        if let Some(plan) = &self.sidebar_import {
            reviews.push(
                json!({"kind":"sidebars","scope":plan.scope(),"changes":plan.count(),
                "ignored":plan.ignored,"digest":plan.token()}),
            );
        }
        if let Some(plan) = &self.bookmark_import {
            reviews.push(
                json!({"kind":"bookmarks","scope":"vault","changes":plan.count(),
                "pageOffset":plan.offset,"digest":plan.token()}),
            );
        }
        if let Some(plan) = &self.ribbon_import {
            reviews.push(
                json!({"kind":"ribbon","scope":"vault","changes":plan.count(),
                "ignored":plan.ignored,"digest":plan.token()}),
            );
        }
        if let Some(plan) = &self.appearance_import {
            reviews.push(json!({"kind":"appearance","scope":"allVaults","changes":plan.count(),"digest":plan.token()}));
        }
        if let Some(plan) = &self.css_review {
            reviews.push(json!({"kind":"css","digest":plan.token(),"scope":"allVaults","canApply":plan.changed(),"discardsSnippets":plan.discards_snippets()}));
        }
        if let Some(stamp) = &self.css_pending {
            reviews.push(json!({"kind":"cssLoading","digest":digest_hex(&format!("{stamp:p}"))}));
        }
        reviews
    }

    pub(super) fn cancel_review(&mut self, kind: &str) {
        match kind {
            "hotkeyReset" => self.reset_review = None,
            "filterCapture" => self.chord_filter = None,
            "hotkeyCapture" => {
                self.capture = None;
                self.transfer = None;
                self.reset_review = None;
            }
            "hotkeys" => {
                self.shortcut_import = None;
                self.body_scroll.set_offset(Point::default());
            }
            "editor" | "corePlugins" => self.editor_import = None,
            "propertyTypes" => self.type_import = None,
            "sidebars" => self.sidebar_import = None,
            "bookmarks" => self.bookmark_import = None,
            "ribbon" => self.ribbon_import = None,
            "appearance" => self.appearance_import = None,
            "css" => self.css_review = None,
            "cssLoading" => {
                self.css_pending = None;
                return;
            }
            _ => return,
        }
        self.error.clear();
    }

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
        self.reset_review = None;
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
        let row = self.navigation.reveal.take().or_else(|| {
            let key = self.navigation.module.take()?;
            self.navigation
                .rows
                .iter()
                .find(|r| r.module == Some(key))
                .cloned()
        });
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
        choice: &mut Option<Pending>,
    ) -> Reply {
        let p = &desk.workspace;
        let query = self.query.read(cx).value().to_string();
        let pending = self.navigation.positioning
            || self.navigation.page != Some(self.page)
            || (self.page == 5
                && query.trim().is_empty()
                && self.shortcut_text != self.shortcut_query.read(cx).value().as_ref())
            || self.last_query != query.trim().to_lowercase();
        let busy = self.recovery.restoring
            || self.recovery.composing(cx)
            || cx.has_active_drag()
            || self
                .fields
                .iter()
                .chain([
                    &self.query,
                    &self.shortcut_query,
                    &self.mapping_query,
                    &self.font_query,
                    &self.dictionary.input,
                ])
                .any(|f| f.read(cx).is_composing());
        let reviews = self.active_reviews(desk);
        let review = !reviews.is_empty() || self.font_slot.is_some();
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
            || drafts[19] != p.pair_selection.excluded_files
            || drafts[16] != p.canvas_folder
            || drafts[17] != p.attachment_folder
            || drafts[18] != p.new_note_folder
            || drafts[23].trim() != p.uri_vault_id;
        let mut actions = vec![];
        let journal_form = if desk.v.name().is_some()
            && query.trim().is_empty()
            && matches!(self.page, 7..=10 | 12)
            && !busy
            && !pending
            && !review
        {
            let page = self.page;
            let section = journal_section(page);
            let current = &p.journal;
            let draft = self.edited(current, page, cx);
            let conflicts = self.journal_conflicts(page, current);
            let stale = !conflicts.is_empty();
            if stale {
                actions.push("resolveJournal");
            }
            let changed = self.journal_dirty(page, current, cx);
            if !changed && !stale {
                actions.push("stageJournal");
            } else {
                actions.push("resetJournal");
                if !stale && draft != *current {
                    actions.push("saveJournal");
                }
            }
            Some(json!({"page":page,"section":match page {
                7=>"daily",8=>"templates",9=>"unique",10=>"random",_=>"composer"
            },"stale":stale,"conflicts":conflicts,"dirty":changed,"saved":section.snapshot(current),"draft":section.snapshot(&draft)}))
        } else {
            None
        };
        if !busy && !pending {
            actions.push("scroll");
            if reviews
                .iter()
                .any(|r| r["kind"] == "hotkeyReset" && r["canReassign"] == true)
            {
                actions.push("confirmReset");
            }
            if self.capture.is_some() {
                actions.push("enterHotkey");
                if reviews.iter().any(|r| r["conflict"]["current"] == true) {
                    actions.push("confirmTransfer");
                }
            }
            if self.chord_filter.as_deref() == Some("") {
                actions.push("enterFilter");
            }
            if !reviews.is_empty() {
                actions.push("cancelReview");
                if reviews.iter().any(|r| r.get("changes").is_some()) {
                    actions.push("selectReviewRow");
                }
                if self.shortcut_import.is_some()
                    || self.type_import.is_some()
                    || self.bookmark_import.is_some()
                    || self.ribbon_import.is_some()
                    || self.sidebar_import.is_some()
                {
                    actions.push("selectReviewAll");
                }
                if let Some(plan) = &self.type_import {
                    if plan.offset > 0 {
                        actions.push("previousTypes");
                    }
                    if plan.offset + type_import::PAGE < plan.preview.0.len() {
                        actions.push("nextTypes");
                    }
                }
                if reviews.iter().any(|r| r["kind"] == "hotkeys") {
                    actions.push("mergeHotkeys");
                    if self.shortcut_import.as_ref().is_some_and(|(_, p)| {
                        p.picker.is_none()
                            && p.rows
                                .iter()
                                .any(|r| r.selectable() && r.accepted.len() > 1)
                    }) {
                        actions.push("selectReviewKey");
                    }
                    if self
                        .shortcut_import
                        .as_ref()
                        .is_some_and(|(_, p)| p.rows.iter().any(|r| p.can_map(r)))
                    {
                        actions.push("mapHotkey");
                    }
                }
                if reviews
                    .iter()
                    .any(|r| r["changes"].as_u64().unwrap_or(0) > 0 || r["canApply"] == true)
                {
                    actions.push("applyReview");
                }
            }
            if !review {
                actions.extend(["focus", "search", "page", "close", "openFont"]);
                if self.page == 1
                    && query.trim().is_empty()
                    && !desk.appearance.theme_colors.is_empty()
                {
                    actions.push("copyCss");
                }
                if desk.v.name().is_some() {
                    actions.extend(["filterHotkeys", "openReview"]);
                    if self.dictionary.row.is_some() {
                        if self.dictionary.open {
                            actions.extend([
                                "closeDictionary",
                                "searchDictionary",
                                "refreshDictionary",
                            ]);
                            if self.dictionary.offset > 0 {
                                actions.push("previousWords");
                            }
                            if self.dictionary.offset + dictionary::PAGE < self.dictionary.count() {
                                actions.push("nextWords");
                            }
                        } else {
                            actions.push("openDictionary");
                        }
                    }
                }
                if self
                    .navigation
                    .commands
                    .iter()
                    .any(|r| r["page"] == 5 && r["editable"] == true)
                {
                    actions.push("captureHotkey");
                    if self
                        .navigation
                        .commands
                        .iter()
                        .any(|r| r["page"] == 5 && r["resetReview"].is_object())
                    {
                        actions.push("reviewReset");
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
            json!({"query":self.shortcut_query.read(cx).value().to_string(),"category":CATEGORIES[self.filter],"chord":self.chord_filter,"conflictCount":hotkeys::conflicts(p,&desk.layouts).len(),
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
        let css_modes: &[&str] =
            if desk.appearance.theme_colors.is_empty() && desk.appearance.css_snippets.is_some() {
                &["replace", "reset"]
            } else if desk.appearance.theme_colors.is_empty() {
                &["replace"]
            } else {
                &["replace", "merge", "reset"]
            };
        let state = json!({"open":true,"journalForm":journal_form,"cssModes":css_modes,"hasError":!self.error.is_empty(),"dictionary":dictionary,"fontPicker":font_picker,"hotkeyFilter":filter,"focusedCommand":focused_command,"pending":pending,"busy":busy,"review":review,"reviews":reviews,"dirty":dirty,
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
                        "row":r.index,"page":r.page,"title":r.title,"hasControl":r.has_control,
                        "module":r.module,"commandCount":r.command_count.total,"assignedCount":r.command_count.assigned,
                        "customCount":r.command_count.custom,"conflictCount":r.command_count.conflicts,"disabledCount":r.command_count.disabled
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
        let detail = if a["list"] == "review" {
            Some(self.review_rows(a, desk)?)
        } else {
            None
        };
        if let Some(result) = respond(state, rows, commands, detail, id, name, a)? {
            return Ok(result);
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        if !actions.contains(&op) {
            return Err("Action unavailable. Finish any active review or input first");
        }
        match op {
            "captureHotkey" | "enterHotkey" | "confirmTransfer" | "enterFilter" | "reviewReset"
            | "confirmReset" => {
                let (result, edit) = self.capture_action(op, a, desk, w, cx)?;
                *choice = edit.map(|edit| Pending::Shortcut(cx.entity(), Box::new(edit)));
                cx.notify();
                return Ok(result);
            }
            "resolveJournal" => {
                check_parameters(a, &["field", "useSaved"])?;
                let key = a["field"].as_str().ok_or("Select a conflicting field")?;
                let use_saved = a["useSaved"].as_bool().ok_or("Set useSaved explicitly")?;
                self.resolve_journal_field(&p.journal, key, use_saved, w, cx)?;
            }
            "stageJournal" | "resetJournal" => {
                let source = if op == "stageJournal" {
                    check_parameters(a, &["source", "fromClipboard"])?;
                    Some(match (a.get("source"), a.get("fromClipboard")) {
                        (Some(Value::String(text)), None) => text.clone(),
                        (None, Some(Value::Bool(true))) => cx
                            .read_from_clipboard()
                            .and_then(|item| item.text())
                            .ok_or("Clipboard text required")?,
                        _ => return Err("Choose source or fromClipboard=true"),
                    })
                } else {
                    check_parameters(a, &["discardDrafts"])?;
                    if a["discardDrafts"] != true {
                        return Err("Confirm discardDrafts=true for this form");
                    }
                    None
                };
                let ignored =
                    self.load_journal_fields(self.page, &p.journal, source.as_deref(), w, cx)?;
                self.error.clear();
                cx.notify();
                return Ok(
                    json!({"accepted":true,"page":self.page,"ignored":ignored,"saved":false}),
                );
            }
            "saveJournal" => {
                check_parameters(a, &["reviewed"])?;
                if a["reviewed"] != true {
                    return Err("Review journalForm.draft and confirm reviewed=true");
                }
                let draft = self.edited(&p.journal, self.page, cx);
                *choice = Some(Pending::Journal(cx.entity(), self.page, Box::new(draft)));
            }
            "copyCss" => {
                check_parameters(a, &["cssSha256", "overwriteClipboard"])?;
                let css = desk.appearance.theme_colors.to_css();
                let digest = digest_hex(&css);
                if a["cssSha256"] != digest || a["overwriteClipboard"] != true {
                    return Err(
                        "Check desktop_css_colors cssSha256 and confirm overwriteClipboard=true",
                    );
                }
                let bytes = css.len();
                cx.write_to_clipboard(ClipboardItem::new_string(css));
                return Ok(json!({"copied":true,"cssSha256":digest,"cssBytes":bytes}));
            }
            "openReview" => {
                return self.open_review(a, desk, w, cx);
            }
            "selectReviewRow" | "selectReviewAll" | "previousTypes" | "nextTypes"
            | "mergeHotkeys" | "selectReviewKey" | "mapHotkey" | "applyReview" => {
                *choice = self.edit_review(op, a, desk, cx)?;
            }
            "cancelReview" => {
                check_parameters(a, &["kind", "discardDrafts"])?;
                let kind = a["kind"].as_str().ok_or("Choose a review kind")?;
                if !reviews.iter().any(|r| r["kind"] == kind) || a["discardDrafts"] != true {
                    return Err("Choose an active review and confirm discardDrafts=true");
                }
                self.cancel_review(kind);
            }
            "openDictionary" | "closeDictionary" | "refreshDictionary" => {
                check_parameters(a, &[])?;
                self.dictionary.open = op != "closeDictionary";
                self.dictionary.generation = None;
                if op == "openDictionary" {
                    self.show_result(
                        self.dictionary
                            .row
                            .ok_or("Reveal the personal dictionary row first")?,
                        w,
                        cx,
                    );
                }
            }
            "searchDictionary" => {
                check_parameters(a, &["query"])?;
                let q = a["query"]
                    .as_str()
                    .filter(|s| s.len() <= 4096 && !s.chars().any(char::is_control))
                    .ok_or("Expected a single-line query")?;
                self.dictionary
                    .input
                    .update(cx, |field, cx| field.set_value(q.to_owned(), w, cx));
                self.dictionary.offset = 0;
            }
            "previousWords" | "nextWords" => {
                check_parameters(a, &[])?;
                self.dictionary.page(op == "nextWords");
            }
            "openFont" | "searchFont" | "previousFonts" | "nextFonts" | "highlightFont"
            | "applyFont" | "resetFont" | "backFonts" | "appendFont" | "raiseFont"
            | "lowerFont" | "removeFont" => {
                *choice = self.font_action(op, a, desk, w, cx)?.map(Pending::Font);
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
                check_parameters(a, &["category", "chord", "query"])?;
                let category = match a.get("category") {
                    Some(category) => CATEGORIES
                        .iter()
                        .position(|s| category == s)
                        .ok_or("Unknown category")?,
                    None => 0,
                };
                let chord = a
                    .get("chord")
                    .map(|key| {
                        key.as_str()
                            .and_then(hotkeys::parse_chord)
                            .ok_or("Expected a canonical hotkey")
                    })
                    .transpose()?;
                let query = match a.get("query") {
                    Some(value) => value
                        .as_str()
                        .filter(|s| !s.contains(['\n', '\r', '\0']))
                        .ok_or("Expected a single-line query")?,
                    None => "",
                };
                self.select_page(5, w, cx);
                if !query.is_empty() {
                    self.shortcut_text = query.to_string();
                    self.shortcut_query
                        .update(cx, |q, cx| q.set_value(query.to_owned(), w, cx));
                }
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
