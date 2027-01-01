use super::*;

fn media_record(state: &vault::MediaWindowState) -> serde_json::Value {
    serde_json::json!({
        "placement":state.window, "zoomMilli":state.zoom_milli, "scroll":state.scroll,
        "resumeMs":state.audio_position.map(vault::AudioPosition::milliseconds),
        "segment":state.segment().map(|time| {
            let (start, end) = time.milliseconds();
            serde_json::json!({"startMs":start, "endMs":end})
        })
    })
}
use crate::mcp_session::{check_parameters, digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

pub(super) const STALE: &str =
    "Workspace list, form or current layout changed. Refresh desktop_layouts.";
const INVALID: &str = "Unavailable workspace operation or arguments";

impl Operation {
    fn id(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Rename => "rename",
            Self::Copy => "copy",
            Self::Replace => "replace",
            Self::Delete => "delete",
        }
    }
}

fn import_snapshot(edit: &Edit) -> Result<String, &'static str> {
    if let Some(batch) = &edit.batch {
        serde_json::to_string(&(&edit.before, batch, edit.imported))
            .map(|s| digest_hex(&s))
            .map_err(|_| INVALID)
    } else {
        snapshot_id(&edit.before)
    }
}

pub(super) fn snapshot_id(layout: &Layout) -> Result<String, &'static str> {
    serde_json::to_string(layout)
        .map(|s| digest_hex(&s))
        .map_err(|_| INVALID)
}

impl Desk {
    fn layout_token(
        &self,
        pending: &[pending::Entry],
        screens: &[crate::placement::Screen],
        w: &Window,
        cx: &mut App,
    ) -> Result<String, &'static str> {
        let captured_pages = self.page_token_states(self.graph_groups().len(), cx);
        let form = self.manager.as_ref().map(|m| {
            json!([
                format!("{:?}", m.name.entity_id()),
                m.name.read(cx).value().as_ref(),
                m.filter.read(cx).value().as_ref(),
                m.expanded,
                m.cursor,
                m.scroll_state(),
                m.filter.read(cx).focus_handle(cx).is_focused(w),
                m.name.read(cx).focus_handle(cx).is_focused(w),
                m.editing.as_ref().map(|e| (
                    e.op.id(),
                    &e.source,
                    e.imported,
                    e.imported.map(|_| &e.before),
                    &e.batch
                )),
                m.message
            ])
        });
        // The layout itself can stay unchanged while the page restore plan
        // changes (a tab was forgotten, a video disappeared or web was disabled).
        let remembered = self
            .web
            .items
            .iter()
            .enumerate()
            .filter(|(_, page)| page.remembered())
            .filter_map(|(i, page)| {
                self.web.key(i).map(|key| {
                    (
                        format!("{:p}", key.as_ptr()),
                        page.suspended,
                        page.host.is_some(),
                    )
                })
            })
            .collect::<Vec<_>>();
        let videos = self
            .layouts
            .named
            .values()
            .flat_map(|layout| &layout.pages)
            .filter(|page| page.video_time.is_some())
            .map(|page| self.v.indexed_page_source(&page.target))
            .collect::<Vec<_>>();
        let data = serde_json::to_string(&(
            (
                self.workspace.graph,
                self.workspace.canvas,
                self.workspace.bases,
                self.workspace.files_enabled,
                self.workspace.show_other_files,
                format!("{:p}", std::sync::Arc::as_ptr(&self.v)),
            ),
            self.workspace.web,
            self.workspace.swapped_sidebars,
            remembered,
            (
                videos,
                screens.iter().map(|s| s.fingerprint()).collect::<Vec<_>>(),
            ),
            captured_pages,
            &self.layouts.named,
            &self.layouts.shortcuts,
            &self.layouts.command_ids,
            form,
            self.appearance.language.key(),
            pending
                .iter()
                .map(pending::Entry::record)
                .collect::<Vec<_>>(),
            self.layout_ready().is_ok(),
            self.audio.busy(),
            format!("{:p}", std::sync::Arc::as_ptr(&self.vault_session)),
        ))
        .map_err(|_| INVALID)?;
        Ok(digest_hex(&data))
    }

    #[expect(clippy::too_many_arguments)]
    fn read_layouts(
        &mut self,
        review: &mut PlaybackReview,
        a: &Value,
        token: &str,
        pending: &[pending::Entry],
        screens: &[crate::placement::Screen],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let continuing = offset > 0 || a.get("itemOffset").is_some();
        if (continuing || a.get("token").is_some()) && a["token"] != token {
            return Err(STALE);
        }
        let mut out = json!({"token":token,"manager":self.manager.is_some(),"windowsPending":self.layout_ready().is_err(),
            "savedCount":self.layouts.named.len()});
        let blockers = pending.iter().filter(|r| r.blocked).count();
        let ready = blockers == 0
            && self.layout_ready().is_ok()
            && !self.jump_busy(cx)
            && !self.audio.busy()
            && !self.mcp_background_except_forms()
            && self.trash.is_none()
            && self.drafts.is_none()
            && !cx.has_active_drag()
            && self
                .manager
                .as_ref()
                .is_none_or(|m| m.editing.is_none() && !m.composing(cx));
        out["pendingCount"] = json!(pending.len());
        out["blockedCount"] = json!(blockers);
        out["dirtyNoteCount"] = json!(pending.iter().filter(|r| r.dirty).count());
        out["audioBusy"] = json!(self.audio.busy());
        out["currentDisplayNumber"] = json!(placements::current(screens).map(|s| s.number));
        out["displays"] = json!(
            screens
                .iter()
                .filter(|s| s.allowed && s.uuid.is_some())
                .map(
                    |s| json!({"displayNumber":s.number,"current":s.current,"primary":s.primary,
                "displayIdentity":s.identity_kind(),"compositorPlaced":s.compositor_placed,
                "workAreaSize":[f32::from(s.work.size.width),f32::from(s.work.size.height)]})
                )
                .collect::<Vec<_>>()
        );
        if a["pending"] == true {
            if offset > pending.len()
                || !a.as_object().is_some_and(|obj| {
                    obj.keys().all(|k| {
                        matches!(
                            k.as_str(),
                            "pending" | "token" | "offset" | "limit" | "itemOffset"
                        )
                    })
                })
            {
                return Err(INVALID);
            }
            let rows = pending
                .iter()
                .skip(offset)
                .take(limit)
                .map(pending::Entry::record);
            let (items, next) = record_page(a, offset, pending.len(), rows)?;
            out["items"] = json!(items);
            out["nextOffset"] = json!(next);
            out["total"] = json!(pending.len());
            return Ok(out);
        }
        let mut q = String::new();
        if let Some(m) = &self.manager {
            q = m.query(cx);
            let name = m.name.read(cx).value();
            let filter = m.filter.read(cx).value();
            let selected = m.cursor.and_then(|index| {
                self.layouts
                    .named
                    .iter()
                    .filter(|(name, data)| preview::matches(name, data, &q))
                    .nth(index)
                    .map(|(name, _)| (index + 1, name))
            });
            let focus = if m.filter.read(cx).focus_handle(cx).is_focused(w) {
                Some("filter")
            } else if m.name.read(cx).focus_handle(cx).is_focused(w) {
                Some("name")
            } else {
                None
            };
            out["form"] = json!({"input":(name.len()<=4096).then_some(name.as_ref()),"query":(filter.len()<=16384).then_some(filter.as_ref()),
                "scroll":m.scroll_state(),
                "selected":selected.map(|(_,name)|name),"position":selected.map(|(i,_)|i),"focus":focus,
                "composing":m.composing(cx),"expanded":m.expanded,"message":m.message,
                "mode":m.editing.as_ref().map_or("create",|e|e.op.id()),"source":m.editing.as_ref().map(|e|&e.source)});
        }
        let draft = self
            .manager
            .as_ref()
            .and_then(|m| m.editing.as_ref())
            .filter(|e| e.op == Operation::Import);
        if let Some(counts) = draft.and_then(|e| e.imported) {
            out["form"]["import"] = json!(counts);
        }
        if let Some(edit) = draft.filter(|e| e.batch.is_some()) {
            out["form"]["import"]["names"] =
                json!(edit.imports("").map(|(name, _)| name).collect::<Vec<_>>());
            if let Some(batch) = &edit.batch {
                out["form"]["import"]["entries"] = json!(batch.sources.iter().map(|(name,(source,skipped))| json!({"name":name,"source":source,"skipped":skipped})).collect::<Vec<_>>());
            }
            out["form"]["import"]["batchSnapshot"] = json!(import_snapshot(edit)?);
        }
        let imported = a["imported"] == true;
        let current = a["current"] == true;
        let name = a["name"].as_str();
        let graphs = a["graphs"] == true;
        let searches = a["readingSearches"] == true;
        let vault_searches = a["vaultSearches"] == true;
        let file_trees = a["fileTrees"] == true;
        let tabs = a["documentTabs"] == true;
        let positions = a["stripPositions"] == true;
        let inspector = a["inspectors"] == true;
        let note_states = a["noteStates"] == true;
        let navigation = a["navigationHistory"] == true;
        let windows = a["windowPlacements"] == true;
        if imported
            && (current
                || draft.is_none()
                || name.is_some() && draft.is_none_or(|e| e.batch.is_none()))
            || current && name.is_some()
            || a["changes"] == true && !current
            || [
                graphs,
                searches,
                vault_searches,
                file_trees,
                tabs,
                positions,
                inspector,
                note_states,
                navigation,
                windows,
            ]
            .into_iter()
            .filter(|v| *v)
            .count()
                > 1
            || (graphs
                || searches
                || vault_searches
                || file_trees
                || tabs
                || positions
                || inspector
                || note_states
                || navigation
                || windows)
                && (a["changes"] == true || !current && !imported && name.is_none())
        {
            return Err(INVALID);
        }
        let live;
        let data = if imported {
            out["imported"] = json!(true);
            let edit = draft.ok_or(INVALID)?;
            if edit.batch.is_some() {
                let (selected, layout) = edit
                    .imports("")
                    .find(|(key, _)| name.is_none_or(|n| n == *key))
                    .ok_or(INVALID)?;
                out["importedName"] = json!(selected);
                Some(layout)
            } else {
                Some(&edit.before)
            }
        } else if let Some(name) = name {
            Some(self.layouts.named.get(name).ok_or(INVALID)?)
        } else if current {
            live = if continuing
                || a.get("snapshot").is_some()
                || self
                    .manager
                    .as_ref()
                    .is_some_and(|m| m.replacement.is_some())
            {
                self.reviewed_layout(w, cx, Some(review))
            } else {
                let (layout, clocks) = self.layout_for_review(w, cx);
                *review = clocks;
                layout
            };
            Some(&live)
        } else {
            None
        };
        let (total, (items, next)) = if let Some(data) = data {
            let snapshot = snapshot_id(data)?;
            if (continuing || a.get("snapshot").is_some()) && a["snapshot"] != snapshot {
                return Err(STALE);
            }
            let docs = self.layout_documents(data);
            let n = docs.len();
            out["snapshot"] = json!(snapshot);
            out["name"] = json!(name);
            out["current"] = json!(current);
            let panes = preview::panes_in(data, self.appearance.language);
            out["dividers"] = Value::Array(
                grid::saved_dividers(data)
                    .iter()
                    .map(grid::Divider::record)
                    .collect(),
            );
            out["panes"] = Value::Array(
                panes
                    .iter()
                    .map(|p| json!({"group":p.group,"visualGroup":p.visual_group,"rect":p.rect,"selected":p.selected}))
                    .collect(),
            );
            out["summary"] = json!(summary(data, self.appearance.language));
            out["ribbon"] = json!(data.ribbon);
            out["sidebars"] =
                preview::Panels::from_layout(data).record(self.workspace.swapped_sidebars);
            let mut page_counts = std::collections::BTreeMap::new();
            for (_, entry) in docs.iter().filter_map(|d| d.page) {
                *page_counts.entry(entry.action.code()).or_insert(0usize) += 1;
            }
            out["pageRestore"] = json!(page_counts);
            let saved_windows = placements::rows(data);
            out["windowPlacementCount"] = json!(saved_windows.len());
            out["unavailableDisplayCount"] = json!(
                saved_windows
                    .iter()
                    .filter(|e| e.available(screens) == Some(false))
                    .count()
            );
            out["stripPositionCount"] = json!(data.group_strips.len() + data.window_strips.len());
            let trees = trees::rows(data).collect::<Vec<_>>();
            out["fileTreeCount"] = json!(trees.len());
            out["incompleteTreeSelections"] = json!(
                trees
                    .iter()
                    .filter(|t| t.unavailable(self).next().is_some())
                    .count()
            );
            out["vaultSearchCount"] = json!(searches::count(data));
            out["readingSearchCount"] =
                json!(data.group_reading_searches.len() + data.window_reading_searches.len());
            out["disabledIndexedGraphs"] = json!(if self.workspace.graph {
                0
            } else {
                preview::graphs(data)
                    .filter(|g| self.graph_indexed(g))
                    .count()
            });
            out["disabledIndexedFiles"] = json!(
                docs.iter()
                    .filter(|doc| doc.indexed && doc.module_disabled(self))
                    .count()
            );
            out["missingFromIndex"] = json!(
                docs.iter().filter(|d| !d.indexed).count()
                    + preview::graphs(data)
                        .filter(|g| !self.graph_indexed(g))
                        .count()
            );
            out["display"] = json!({"left":data.left,"right":data.right,"rightTab":data.right_tab,"bookmarks":data.bookmarks,
                "stacked":data.stacked,"stackedEditorWindows":data.window_stacked.len()+data.blank_windows.iter().filter(|w|w.stacked).count(),"graph":data.graph.is_some(),"backgroundGraphGroup":data.graph_group,"graphWindows":data.graph_windows.len(),"graphTabs":data.extra_graphs.len()+usize::from(data.graph.is_some()),"visibleGraphTabs":data.peer_graphs.len()+usize::from(data.graph.as_ref().is_some_and(|g|g.active)),"graphEnabled":self.workspace.graph,"search":data.shows_search(),
                "query":(data.query.len()<=16384).then_some(&data.query),"caseSensitive":data.case_sensitive,
                "groupCount":1+preview::groups(data).count()});
            let changes = self
                .manager
                .as_ref()
                .and_then(|m| m.editing.as_ref())
                .filter(|e| current && e.op == Operation::Replace)
                .map(|edit| {
                    let changes = preview::changes(&edit.before, data, self.appearance.language);
                    out["reviewCurrent"] = json!(edit.changes == changes);
                    out["changeCount"] = json!(changes.len());
                    changes
                });
            if windows {
                let count = saved_windows.len();
                let rows = saved_windows
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|state| state.record(screens));
                (count, record_page(a, offset, count, rows)?)
            } else if navigation {
                let stacks = navigation_history::stacks(data);
                let count = stacks.iter().map(|stack| stack.len()).sum::<usize>();
                let rows = stacks
                    .iter()
                    .flat_map(|stack| stack.records())
                    .skip(offset)
                    .take(limit);
                (count, record_page(a, offset, count, rows)?)
            } else if note_states {
                let states = note_states::rows(data);
                let count = states.len();
                let rows = states
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|state| state.record());
                (count, record_page(a, offset, count, rows)?)
            } else if inspector {
                let sections = inspectors::rows(data, self.appearance.language);
                let count = sections.len();
                let rows = sections
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|section| section.record());
                (count, record_page(a, offset, count, rows)?)
            } else if positions {
                let anchors = strips::anchors(data);
                let count = anchors.len();
                let rows = anchors
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|pos| pos.record());
                (count, record_page(a, offset, count, rows)?)
            } else if tabs {
                let slots = strips::slots(data);
                let count = slots.len();
                let plan = strips::forecast(self, &slots, &docs);
                let rows = plan
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|slot| slot.record());
                (count, record_page(a, offset, count, rows)?)
            } else if file_trees {
                let count = trees.len();
                let rows = trees
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|t| t.record(self));
                (count, record_page(a, offset, count, rows)?)
            } else if vault_searches {
                let count = searches::count(data);
                let rows = searches::rows(data)
                    .skip(offset)
                    .take(limit)
                    .map(|s| s.record());
                (count, record_page(a, offset, count, rows)?)
            } else if searches {
                let count = data.group_reading_searches.len() + data.window_reading_searches.len();
                let rows = preview::reading_finds(data)
                    .skip(offset)
                    .take(limit)
                    .map(|find| find.record());
                (count, record_page(a, offset, count, rows)?)
            } else if graphs {
                let count = preview::graphs(data).count();
                let choices = self.graph_fallbacks(data);
                let rows = preview::graphs(data).skip(offset).take(limit).map(|graph| {
                    let mut row = graph.record();
                    row["indexed"] = json!(self.graph_indexed(&graph));
                    row["moduleDisabled"] = json!(!self.workspace.graph);
                    row["fallbackGraphTab"] = json!(graph.fallback(&choices));
                    row["detail"] = json!(graph.detail(self.appearance.language));
                    row
                });
                (count, record_page(a, offset, count, rows)?)
            } else if a["changes"] == true {
                let changes = changes.ok_or(INVALID)?;
                let n = changes.len();
                let rows = changes.iter().skip(offset).take(limit).map(
                    |change| match change {
                        preview::Change::Placement { added, state } => {
                            let mut row = state.record(screens);
                            row["change"] = json!(if *added { "added" } else { "removed" });
                            row
                        }
                        preview::Change::Divider { added, state } => {
                            let mut row = state.record();
                            row["kind"] = json!("divider");
                            row["change"] = json!(if *added { "added" } else { "removed" });
                            row
                        }
                        preview::Change::StripPosition { added, state } => {
                            let mut row = state.record();
                            row["change"] = json!(if *added { "added" } else { "removed" });
                            row
                        }
                        preview::Change::DocumentTab { added, state } => {
                            let mut row = state.record();
                            row["change"] = json!(if *added { "added" } else { "removed" });
                            row
                        }
                        preview::Change::FileTree { added, state } => {
                            let mut row = state.record(self);
                            row["change"] = json!(if *added { "added" } else { "removed" });
                            row
                        }
                        preview::Change::VaultSearch { added, state, fields } => {
                            let mut row = state.record();
                            row["changedFields"] = json!(fields);
                            row["change"] = json!(if *added { "added" } else { "removed" });
                            row
                        }
                        preview::Change::Navigation { added, state } => {
                            let mut row = state.record();
                            row["change"] = json!(if *added { "added" } else { "removed" });
                            row
                        }
                        preview::Change::NoteState { added, state } => {
                            let mut row = state.record();
                            row["change"] = json!(if *added { "added" } else { "removed" });
                            row
                        }
                        preview::Change::Inspector { added, state } => {
                            let mut row = state.record();
                            row["change"] = json!(if *added { "added" } else { "removed" });
                            row
                        }
                        preview::Change::ReadingFind { added, state } => {
                            let mut row = state.record();
                            row["change"] = json!(if *added { "added" } else { "removed" });
                            row
                        }
                        preview::Change::Media{added,path,state} => json!({"kind":"mediaWindow","path":path,
                            "change":if *added{"added"}else{"removed"},"mediaWindow":media_record(state)}),
                        preview::Change::Page{added,slot,state,..} => json!({"kind":"page","slot":slot,
                            "change":if *added{"added"}else{"removed"},"page":state}),
                        preview::Change::Ribbon{added,state} => json!({"kind":"ribbon","ribbon":state,
                            "change":if *added{"added"}else{"removed"}}),
                        preview::Change::Panels{added,state} => json!({"kind":"sidebars","sidebars":state.record(self.workspace.swapped_sidebars),
                            "change":if *added{"added"}else{"removed"}}),
                        preview::Change::Path(added,path) => json!({"change":if *added{"added"}else{"removed"},"path":path}),
                        preview::Change::Linked{added,path,detail} => json!({"kind":"linkedBacklinks","path":path,
                            "change":if *added{"added"}else{"removed"},"detail":detail}),
                        preview::Change::Graph{window,tab,added,detail,digest} => json!({"kind":"graph","windowIndex":window,"tabIndex":tab,
                            "change":if *added{"added"}else{"removed"},"detail":detail,"digest":digest}),
                    },
                );
                (n, record_page(a, offset, n, rows)?)
            } else {
                let linked = preview::linked_panels(data, self.appearance.language);
                let rows=docs.iter().skip(offset).take(limit).map(|d| {
                    let visual = d.groups.iter().map(|&group| panes.iter().find(|p| p.group == group)
                        .map_or(group, |p| p.visual_group)).collect::<Vec<_>>();
                    let mut row = json!({"kind":d.kind,"path":d.path,"linkedBacklinks":linked.get(d.path),"linkedSizes":data.linked_sizes.get(d.path),"documentFooter":data.document_footers.get(d.path),"groups":d.groups,"visualGroups":visual,"indexed":d.indexed,"moduleDisabled":d.module_disabled(self),"detached":d.detached,"detail":d.detail});
                    if matches!(d.kind, "media" | "picture" | "audio")
                        && let Some(state) = data.media_windows.get(d.path) {
                        row["mediaWindow"] = media_record(state);
                    }
                    if let Some((index, entry)) = d.page {
                        let state = &data.pages[index];
                        row["page"] = json!({"slot":index+1, "restore":entry.action.code(), "group":state.group,
                            "selectedAfterRestore":entry.selected,"fallbackSlot":entry.fallback.map(|i| i + 1),
                            "pinned":state.pinned,"selected":state.selected,"videoTime":state.video_time,"savedPlayback":state.playback,"windowOnLoad":state.window.is_some()});
                    }
                    if d.kind == "pdf" && let Some(tab) = data.pdfs.iter().find(|tab| tab.path == d.path) {
                        row["pdf"] = json!({"page":tab.page,"linkPage":tab.link.as_ref().map(|l| l.page()),
                            "hasRegion":tab.region.is_some(),"textSelectionPage":tab.text_selection.as_ref().map(|s| s.page()),
                            "spread":tab.spread,"fitWidth":tab.zoom==vault::PdfState::FIT_WIDTH,"fitHeight":tab.zoom==vault::PdfState::FIT_HEIGHT,"zoomLevel":(tab.zoom<=5).then_some(tab.zoom),"zoomPercent":vault::PdfState::zoom_percent(tab.zoom),"scroll":tab.scroll});
                    }
                    row
                });
                (n, record_page(a, offset, n, rows)?)
            }
        } else {
            if a.get("snapshot").is_some() {
                return Err(INVALID);
            }
            let matches = self
                .layouts
                .named
                .iter()
                .filter(|(name, data)| preview::matches(name, data, &q))
                .collect::<Vec<_>>();
            let n = matches.len();
            let rows=matches.into_iter().enumerate().skip(offset).take(limit).map(|(rank,(name,data))|json!({
                "position":rank+1,"selected":self.manager.as_ref().is_some_and(|m|m.cursor==Some(rank)),
                "name":name,"summary":summary(data, self.appearance.language),"vaultSearchCount":searches::count(data),"readingSearchCount":data.group_reading_searches.len()+data.window_reading_searches.len(),"shortcuts":self.layouts.shortcuts.get(name),
                "commandId":self.layouts.command_ids.get(name),"canLoad":ready && self.can_switch_layout(name)}));
            (n, record_page(a, offset, n, rows)?)
        };
        if offset > total {
            return Err(INVALID);
        }
        out["items"] = json!(items);
        out["nextOffset"] = json!(next);
        out["total"] = json!(total);
        Ok(out)
    }

    pub(crate) fn mcp_layouts(
        &mut self,
        tool: &str,
        a: &Value,
        review: &mut PlaybackReview,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if !self.workspace.workspaces || self.v.name().is_none() {
            return Err("Enable workspaces in an open vault");
        }
        let pending = self.layout_pending(true, cx);
        let screens = placements::screens(w, cx);
        let token = self.layout_token(&pending, &screens, w, cx)?;
        if tool == "desktop_layouts" {
            return self.read_layouts(review, a, &token, &pending, &screens, w, cx);
        }
        if a["token"] != token {
            return Err(STALE);
        }
        let op = a["operation"].as_str().ok_or(INVALID)?;
        let allowed: &[&str] = match op {
            "show" | "close" | "cancel" | "collapse" => &[],
            "previewImport" => &["json", "includePages"],
            "filter" => &["query"],
            "set" => &["value"],
            "select" | "expand" | "rename" | "copy" | "replace" | "delete" => &["name"],
            "focus" => &["field"],
            "scroll" => &["direction"],
            "load" => &["name", "reviewed", "onCurrentDisplay", "displayNumber"],
            "apply" => &["name", "snapshot", "reviewed"],
            _ => return Err(INVALID),
        };
        check_parameters(a, allowed)?;
        if self.manager.as_ref().is_some_and(|m| m.composing(cx)) || cx.has_active_drag() {
            return Err("Finish manager input first");
        }
        if matches!(op, "close" | "cancel") {
            let m = self.manager.as_ref().ok_or(INVALID)?;
            if op == "cancel" && m.editing.is_some() {
                self.cancel_named(w, cx)
            } else if op == "close" && m.editing.is_none() {
                self.manage(Cmd::DismissLayouts, w, cx)
            } else {
                return Err(INVALID);
            }
            return Ok(json!({"state":if op=="close"{"closed"}else{"cancelled"}}));
        }
        if self.jump_busy(cx)
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.mark_edit.is_some()
            || self.mcp_background_except_forms()
            || self.trash.is_some()
            || self.drafts.is_some()
            || self.file_host.is_some()
        {
            return Err("Finish the current operation first");
        }
        if op == "show" {
            self.show_manager(w, cx);
            if self.manager.is_none() {
                return Err(INVALID);
            }
            return Ok(json!({"state":"open"}));
        }
        let m = self
            .manager
            .as_mut()
            .ok_or("Open the workspace manager first")?;
        if m.editing.is_some() && !matches!(op, "set" | "apply" | "scroll") {
            return Err("Finish or cancel the pending workspace edit");
        }
        let name = || a["name"].as_str().ok_or(INVALID);
        match op {
            "previewImport" => {
                let text = a["json"].as_str().ok_or(INVALID)?;
                let include_pages = match a.get("includePages") {
                    None => false,
                    Some(v) => v.as_bool().ok_or(INVALID)?,
                };
                return Ok(
                    match self.review_workspace_import(text, include_pages, w, cx) {
                        Ok(()) => {
                            json!({"state":"review","source": self.manager.as_ref().and_then(|m|m.editing.as_ref()).map(|e|&e.source)})
                        }
                        Err(message) => json!({"state":"rejected","error":message}),
                    },
                );
            }
            "filter" | "set" => {
                let filtering = op == "filter";
                if m.editing.as_ref().is_some_and(|e| !e.needs_name()) {
                    return Err(INVALID);
                }
                let text = a[if filtering { "query" } else { "value" }]
                    .as_str()
                    .filter(|s| !s.chars().any(char::is_control))
                    .ok_or(INVALID)?;
                let input = if filtering { &m.filter } else { &m.name };
                input.update(cx, |v, cx| {
                    v.set_value(text.to_owned(), w, cx);
                    v.focus(w, cx)
                });
                if filtering {
                    m.reset_filter()
                } else {
                    m.cursor = None
                }
                m.message.clear();
            }
            "scroll" => {
                if !m.scroll_page(a["direction"].as_str().ok_or(INVALID)?) {
                    return Err(INVALID);
                }
            }
            "focus" => match a["field"].as_str() {
                Some("filter") => m.focus_filter(false, w, cx),
                Some("name") => m.name.update(cx, |v, cx| v.focus(w, cx)),
                _ => return Err(INVALID),
            },
            "collapse" => {
                m.expanded = None;
                if let Some(rank) = m.cursor {
                    m.list.scroll_to_item(rank);
                }
            }
            "select" | "expand" | "rename" | "copy" | "replace" | "delete" | "load" => {
                let name = name()?;
                let query = m.query(cx);
                let rank = self
                    .layouts
                    .named
                    .iter()
                    .filter(|(key, data)| preview::matches(key, data, &query))
                    .position(|(key, _)| key == name)
                    .ok_or("Clear the filter or choose a visible workspace")?;
                if op == "load" {
                    if a["reviewed"] != true {
                        return Err("Review the saved layout before loading");
                    }
                    let display = match (a.get("onCurrentDisplay"), a.get("displayNumber")) {
                        (None, None) | (Some(Value::Bool(false)), None) => LoadDisplay::Saved,
                        (Some(Value::Bool(true)), None) => LoadDisplay::Current,
                        (None, Some(value)) => {
                            let number = value.as_u64().ok_or(INVALID)?;
                            let screen = screens
                                .iter()
                                .find(|s| {
                                    s.allowed && s.uuid.is_some() && s.number as u64 == number
                                })
                                .ok_or("Choose a display from desktop_layouts.displays")?;
                            LoadDisplay::Selected(screen.fingerprint())
                        }
                        _ => return Err(INVALID),
                    };
                    let result = self.switch_layout(name, display, w, cx);
                    cx.notify();
                    return Ok(match result {
                        Ok((missing, incomplete)) => {
                            json!({"state":"loaded","missing":missing,"incompleteTreeSelections":incomplete,"windowsPending":self.layout_ready().is_err()})
                        }
                        Err(error) => {
                            if let Some(manager) = &mut self.manager {
                                manager.message = error.clone();
                            }
                            json!({"state":"rejected","error":error})
                        }
                    });
                }
                m.choose(rank, (op != "select").then(|| name.to_owned()));
                m.focus_filter(false, w, cx);
                if !matches!(op, "expand" | "select") {
                    let action = match op {
                        "rename" => Operation::Rename,
                        "copy" => Operation::Copy,
                        "replace" => Operation::Replace,
                        "delete" => Operation::Delete,
                        _ => return Err(INVALID),
                    };
                    self.edit_named(name, action, w, cx);
                }
            }
            "apply" => {
                if a["reviewed"] != true
                    || m.editing.as_ref().map(|e| e.source.as_str()) != a["name"].as_str()
                {
                    return Err("Review the current form and supply the exact source name");
                }
                let mut expected = None;
                if m.editing
                    .as_ref()
                    .is_none_or(|e| e.op == Operation::Replace)
                {
                    let id = a["snapshot"].as_str().ok_or(STALE)?;
                    if id != snapshot_id(&self.reviewed_layout(w, cx, Some(review)))? {
                        return Err(STALE);
                    }
                    expected = Some((id, &*review));
                } else if let Some(edit) = m.editing.as_ref().filter(|e| e.op == Operation::Import)
                {
                    if a["snapshot"] != import_snapshot(edit)? {
                        return Err(STALE);
                    }
                } else if a.get("snapshot").is_some() {
                    return Err(INVALID);
                }
                return Ok(match self.submit_layout(expected, w, cx) {
                    Ok(message) => json!({"state":"saved","message":message}),
                    Err(error) => json!({"state":"rejected","error":error}),
                });
            }
            _ => return Err(INVALID),
        }
        cx.notify();
        Ok(json!({"state":"updated"}))
    }
}
