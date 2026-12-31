use super::*;
#[path = "fold_batch.rs"]
mod batch;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

impl Desk {
    pub(super) fn activate_reader_property(
        &mut self,
        target: PaneTarget,
        click: metadata::Activation,
        m: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.jump_busy(cx)
            || self.special_view() && target == PaneTarget::Active
            || cx.has_active_drag()
        {
            return Err("Finish current operation first");
        }
        let (tab, scroll, embeds) = if target == PaneTarget::Active {
            let tab = self
                .tabs
                .get(self.active)
                .filter(|t| {
                    self.preview()
                        && t.popout.is_none()
                        && !t.opening
                        && t.conflict.is_none()
                        && self.embeds.media_ready(t, cx)
                })
                .ok_or("Reading view changed")?;
            (tab, &tab.reading_scroll, &self.embeds)
        } else {
            let pane = target
                .pane(self)
                .filter(|p| p.state.reading)
                .ok_or("Reading pane changed")?;
            let tab = self
                .tabs
                .iter()
                .find(|t| t.n.path == pane.state.selected && !t.opening && t.conflict.is_none())
                .ok_or("Reading source changed")?;
            if !pane.embeds.media_ready(tab, cx) {
                return Err("Reading source changed");
            }
            (tab, &pane.scroll, &pane.embeds)
        };
        let panel = metadata::panel(&self.workspace, scroll, embeds.viewport.as_deref());
        let cmd = click
            .command(self, tab, panel, m)
            .ok_or("Property changed")?;
        if !self.focus_reader(target, w, cx) {
            return Err("Cannot focus reading view");
        }
        self.action(cmd, w, cx);
        Ok(())
    }
    pub(crate) fn reading_folds(
        &mut self,
        name: &str,
        a: &Value,
        hit: Option<&tab_search::Hit>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if self.mcp_dialog_open() || cx.has_active_drag() {
            return Err("Finish dragging or close dialogs first");
        }
        if let Some((handle, id)) = hit.and_then(|h| h.popout_editor()) {
            return handle
                .update(cx, |_, other, cx| {
                    popout::reading_folds(self, other, cx, id, name, a)
                })
                .map_err(|_| "Reading window closed")?;
        }
        let open_find = name == "desktop_reading_selection_control" && a["operation"] == "find";
        let open_selection =
            name == "desktop_reading_selection_control" && a["operation"] == "openSelection";
        let light = self.appearance.light;
        let split = hit.and_then(|h| h.visible_split_note(self));
        if (open_find || open_selection)
            && self
                .pane_find(split.unwrap_or(PaneTarget::Active))
                .is_some_and(|f| f.composing(cx))
        {
            return Err("Finish IME composition first");
        }
        if let Some(target) = split {
            let pane = target
                .pane(self)
                .filter(|p| p.state.reading)
                .ok_or("Selected pane is not in reading mode")?;
            let tab = self
                .tabs
                .iter()
                .find(|t| t.n.path == pane.state.selected && !t.opening && t.conflict.is_none())
                .ok_or("Reading source changed")?;
            if !pane.embeds.media_ready(tab, cx) {
                return Err("Wait for the reading pane to render");
            }
            // The same note can be visible in several groups. Bind the token to
            // this pane's mirror and share its header state without moving focus.
            let id = pane.mirror.entity_id();
            if name.starts_with("desktop_reading_code") {
                let result = pane.embeds.code.request(
                    id,
                    &pane.embeds.sources,
                    &pane.page,
                    &self.selection_hidden(&pane.page),
                    name,
                    a,
                    w,
                )?;
                if name == "desktop_reading_code_control" {
                    cx.notify();
                }
                return Ok(result);
            }
            if name.starts_with("desktop_reading_selection") {
                let hidden = self.selection_hidden(&pane.page);
                if !pane
                    .scroll
                    .displays(&pane.embeds.viewport, &self.appearance)
                {
                    return Err("Wait for the reading pane to paint");
                }
                let pane = target.pane_mut(self).ok_or("Reading pane changed")?;
                let result = pane.selection.request(
                    id,
                    &pane.scroll,
                    &pane.embeds.sources,
                    &pane.page,
                    &hidden,
                    name,
                    a,
                    cx,
                )?;
                if open_selection {
                    self.open_reader_selection(target, w, cx).map_err(
                        |_| "Selection unavailable. Check source revisions and refresh the reader",
                    )?;
                }
                if open_find {
                    self.start_split_find(target, w, cx);
                }
                if name.ends_with("_control") {
                    cx.notify();
                    w.refresh();
                }
                return Ok(result);
            }
            let scroll = pane.scroll.clone();
            let viewport = pane.embeds.viewport.clone();
            let panel = metadata::panel(&self.workspace, &scroll, viewport.as_deref());
            if name.starts_with("desktop_reading_propert") {
                let (reply, action) = panel.ok_or("No visible properties header")?.actions(
                    self,
                    &tab.n.path,
                    id,
                    tab.e.read(cx).is_editable(),
                    name,
                    a,
                )?;
                if let Some((click, m)) = action {
                    self.activate_reader_property(target, click, m, w, cx)?;
                }
                return Ok(reply);
            }
            let folding = self.workspace.folding();
            let pane = target.pane_mut(self).ok_or("Reading pane changed")?;
            let result = request(
                id,
                &pane.embeds.sources,
                &mut pane.page,
                panel,
                folding,
                light,
                name,
                a,
            )?;
            if name == "desktop_reading_fold_control" {
                pane.scroll.remember_folds(&pane.page);
                if let Some(find) = self.pane_find(target) {
                    find.invalidate_layout();
                }
                cx.notify();
                w.refresh();
            }
            return Ok(result);
        }
        let tab = self.tabs.get(self.active).ok_or("No active note")?;
        let id = tab.e.entity_id();
        if self.special_view()
            || self.graph.is_some()
            || !self.preview()
            || tab.opening
            || tab.popout.is_some()
            || hit.is_some_and(|h| !h.main_editor(id))
            || !self.embeds.media_ready(tab, cx)
        {
            return Err("Focus the reading view and wait for rendering");
        }
        if name.starts_with("desktop_reading_code") {
            let result = self.embeds.code.request(
                id,
                &self.embeds.sources,
                &self.page,
                &self.selection_hidden(&self.page),
                name,
                a,
                w,
            )?;
            if name == "desktop_reading_code_control" {
                cx.notify();
            }
            return Ok(result);
        }
        if name.starts_with("desktop_reading_selection") {
            let hidden = self.selection_hidden(&self.page);
            if !tab
                .reading_scroll
                .displays(&self.embeds.viewport, &self.appearance)
            {
                return Err("Wait for the reading pane to paint");
            }
            let result = self.reader_selection.request(
                id,
                &tab.reading_scroll,
                &self.embeds.sources,
                &self.page,
                &hidden,
                name,
                a,
                cx,
            )?;
            if open_selection {
                self.open_reader_selection(PaneTarget::Active, w, cx)
                    .map_err(
                        |_| "Selection unavailable. Check source revisions and refresh the reader",
                    )?;
            }
            if open_find {
                self.start_reader_find(w, cx);
            }
            if name.ends_with("_control") {
                cx.notify();
            }
            return Ok(result);
        }
        let panel = metadata::panel(
            &self.workspace,
            &tab.reading_scroll,
            self.embeds.viewport.as_deref(),
        );
        if name.starts_with("desktop_reading_propert") {
            if tab.conflict.is_some() {
                return Err("Resolve the note conflict first");
            }
            let (reply, action) = panel.ok_or("No visible properties header")?.actions(
                self,
                &tab.n.path,
                id,
                tab.e.read(cx).is_editable(),
                name,
                a,
            )?;
            if let Some((click, m)) = action {
                self.activate_reader_property(PaneTarget::Active, click, m, w, cx)?;
            }
            return Ok(reply);
        }
        let result = request(
            id,
            &self.embeds.sources,
            &mut self.page,
            panel,
            self.workspace.folding(),
            light,
            name,
            a,
        )?;
        if name == "desktop_reading_fold_control" {
            tab.reading_scroll.remember_folds(&self.page);
            if let Some(find) = self.reader_find.as_ref().filter(|f| f.owner == id) {
                find.invalidate_layout();
            }
            cx.notify();
            w.refresh();
        }
        Ok(result)
    }
}

// Rendered indices distinguish repeated embeds even when their source lines match.
#[expect(
    clippy::too_many_arguments,
    reason = "The request needs both source identity and the current view snapshot"
)]
pub(crate) fn request(
    id: EntityId,
    sources: &Arc<vault::ReadingSources>,
    rows: &mut [vault::ReadingLine],
    panel: Option<metadata::Panel<'_>>,
    folding: vault::Folding,
    light: bool,
    name: &str,
    a: &Value,
) -> Reply {
    if sources.folding != folding {
        return Err("Wait for the reading view to apply folding preferences");
    }
    let read = name == "desktop_reading_folds";
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
    let mut hash = Sha256::new();
    hash.update(format!(
        "reading-folds/{id:?}/{:p}/{}",
        Arc::as_ptr(sources),
        rows.len()
    ));
    let properties = panel.as_ref().map(|p| p.describe());
    hash.update([
        folding.headings as u8,
        folding.indents as u8,
        folding.tab_size,
    ]);
    hash.update(json!(properties).to_string());
    hash.update(json!(colors::tasks(light)).to_string());
    let mut total = 0;
    let mut page = Vec::new();
    let depths = lists::levels(rows);
    let hidden = crate::reading::lists::hidden_rows(rows);
    for (i, row) in rows.iter().enumerate() {
        for (kind, state) in [
            ("block", row.layout.fold_end.map(|_| row.layout.folded)),
            ("callout", row.callout.as_ref().and_then(|c| c.fold)),
        ] {
            let Some(closed) = state else {
                continue;
            };
            hash.update(format!(
                "/{i}/{kind}/{closed}/{}/{:?}/{:?}/{}/{}",
                depths[i],
                row.layout.fold_end,
                row.parent_callout,
                row.source_row,
                row.text.len()
            ));
            hash.update(format!(
                "/{}:{:?}:{}:{:?}/",
                row.layout.list_depth,
                row.layout.marker,
                row.heading_level,
                row.task.as_ref().map(|t| t.done)
            ));
            hash.update(format!(
                "{:?}/{:?}/",
                row.layout.heading_rows, row.layout.indent_columns
            ));
            hash.update(row.text.as_bytes());
            if let Some(origin) = &row.origin {
                hash.update(origin.path.as_bytes());
                hash.update([0]);
                hash.update(origin.revision.as_bytes());
            }
            if read && (offset..offset + limit).contains(&total) {
                page.push(
                    json!({"index":i,"level":depths[i],"kind":kind,"folded":closed,"hidden":hidden[i],
                "label":row.text.chars().take(120).collect::<String>(),
                "codeIndex":row.code.as_ref().map(|_|i),
                "headingLevel":row.heading.then_some(row.heading_level),
                "headingLine":row.layout.heading_rows.map(|(first, _)|u64::from(first)+1),
                "firstBodyLine":row.layout.heading_rows.map(|(_, body)|u64::from(body)+1),
                "listDepth":row.layout.list_depth,
                "indentColumns":row.layout.indent_columns,
                "listMarker":row.layout.marker.filter(|_| row.task.is_none() && !row.heading && row.code.is_none())
                    .map(|_| lists::marker_label(row.layout, light)),
                "taskDone":row.task.as_ref().map(|t|t.done),
                "blockEndIndex":if kind == "block" { row.layout.fold_end } else { None },
                "origin":row.origin.as_ref().map(|o|o.path.chars().take(180).collect::<String>()),
                "sourceLine":u64::from(row.source_row)+1}),
                );
            }
            total += 1;
        }
    }
    let token: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if (!read || offset > 0 || a.get("token").is_some()) && a["token"] != token {
        return Err("Reading view changed. Restart desktop_reading_folds at offset zero");
    }
    if read {
        if offset > total {
            return Err("Offset exceeds fold count");
        }
        let end = offset + page.len();
        return Ok(
            json!({"foldHeading":folding.headings,"foldIndent":folding.indents,"tabSize":folding.tab_size,"properties":properties,"folds":page,"total":total,"offset":offset,"nextOffset":(end<total).then_some(end),"token":token}),
        );
    }
    if let Some(batch) = a.get("folds") {
        if ["index", "kind", "page", "level", "nested", "folded"]
            .iter()
            .any(|k| a.get(*k).is_some())
        {
            return Err("Supply folds without single-row or document options");
        }
        let changes = batch
            .as_array()
            .filter(|v| (1..=1024).contains(&v.len()))
            .ok_or("Expected 1-1024 folds")?;
        batch::apply(rows, changes)?;
        return Ok(json!({"state":"applied","count":changes.len()}));
    }
    let closed = a["folded"].as_bool().ok_or("Expected folded")?;
    if let Some(value) = a.get("level") {
        if !closed
            || ["index", "kind", "page", "nested"]
                .iter()
                .any(|key| a.get(*key).is_some())
        {
            return Err("Supply folded=true and level without row or properties options");
        }
        let level = value
            .as_u64()
            .filter(|n| (1..=6).contains(n))
            .ok_or("Expected level 1 to 6")? as usize;
        lists::set_level(rows, &depths, level);
        let count = depths.iter().filter(|&&d| d == level).count();
        return Ok(json!({"state":"applied","level":level,"folded":true,"count":count}));
    }
    if a["kind"] == "properties" {
        if a.get("index").is_some() || a.get("nested").is_some() {
            return Err("Omit index and nested for properties");
        }
        let panel = panel.ok_or("Reading properties unavailable")?;
        let page = a
            .get("page")
            .map(|n| {
                n.as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or("Expected zero-based page")
            })
            .transpose()?;
        panel.set(closed, page)?;
        return Ok(json!({"state":"applied","properties":panel.describe()}));
    }
    if a.get("page").is_some() {
        return Err("page is only for properties");
    }
    match (a["index"].as_u64(), a["kind"].as_str()) {
        (None, None)
            if a.get("nested").is_none() && a.get("index").is_none() && a.get("kind").is_none() =>
        {
            lists::set_all(rows, closed)
        }
        (Some(i), Some("block"))
            if rows
                .get(i as usize)
                .is_some_and(|r| r.layout.fold_end.is_some()) =>
        {
            lists::set_block(rows, i as usize, a["nested"] == true, closed);
        }
        (Some(i), Some("callout")) => {
            if !lists::set_callout(rows, i as usize, a["nested"] == true, closed) {
                return Err("No foldable callout here");
            }
        }
        _ => return Err("Expected a foldable index and kind or omit both for all rows"),
    }
    Ok(json!({"state":"applied","folded":closed}))
}
