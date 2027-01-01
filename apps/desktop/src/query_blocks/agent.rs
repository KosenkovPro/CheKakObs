use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

pub(crate) enum QueryAction {
    Read(Value),
    CopyResult(String),
    ReadMatch(MatchKey, Weak<()>, String, vault::SearchHit),
    Checked(
        MatchKey,
        Weak<()>,
        String,
        vault::SearchHit,
        search_panel::MatchPart,
    ),
    Reveal(usize),
    SelectSource(bool, usize, Weak<()>, Weak<()>),
    Scroll(ScrollHandle, Pixels),
    Page(usize, usize),
    Control(usize, ResultControl),
    Sort(usize, Option<SearchOrder>),
    Fold(usize, Option<String>, bool),
    Preview(String, Option<u32>, Weak<()>),
    Open {
        path: String,
        hit: Option<vault::SearchHit>,
        opening: SearchOpen,
        version: Weak<()>,
    },
}

impl Desk {
    pub(crate) fn apply_query_action(
        &mut self,
        host: Host,
        action: QueryAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        match action {
            QueryAction::Read(value) => return Ok(value),
            QueryAction::CopyResult(text) => {
                self.search_panel.match_copy = None;
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                return Ok(json!({"state":"copied"}));
            }
            QueryAction::ReadMatch(..) => return Err("Match read requires a verified source"),
            QueryAction::Checked(key, version, path, hit, part) => {
                return self.copy_search_match(path, hit, key.origin(version, w), key, part, cx);
            }
            QueryAction::Reveal(_) => return Err("Reveal requires a note"),
            QueryAction::SelectSource(error_only, row, stamp, version) => {
                self.query_source(error_only, host, row, &stamp, &version, w, cx)
                    .map_err(|_| "Cannot map the query to the current Markdown source. Refresh query blocks")?;
            }
            QueryAction::Scroll(scroll, y) => {
                scroll.set_offset(point(px(0.), -y.min(scroll.max_offset().y)))
            }
            QueryAction::Fold(row, path, closed) => self
                .host_queries(host)
                .ok_or("Query closed")?
                .fold(row, path.as_deref(), closed),
            QueryAction::Sort(row, order) => self
                .host_queries(host)
                .ok_or("Query closed")?
                .sort(row, order),
            QueryAction::Control(id, control) => self.control_results(host, id, control, w, cx)?,
            QueryAction::Page(id, offset) => self
                .host_queries(host)
                .ok_or("Query closed")?
                .page(id, offset),
            QueryAction::Preview(path, row, version) => {
                let window = matches!(host, Host::Window(_)).then(|| w.window_handle());
                return self.agent_search_preview(
                    path,
                    row,
                    preview::SearchSource::Results(version, window),
                    w,
                    cx,
                );
            }
            QueryAction::Open {
                path,
                hit,
                opening,
                version,
            } => self.query_target(
                host,
                path,
                hit.as_ref().map(|h| h.row),
                opening,
                hit.as_ref(),
                version,
                w,
                cx,
            ),
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}

impl Blocks {
    #[expect(
        clippy::too_many_arguments,
        reason = "The request needs both source identity and the current view snapshot"
    )]
    pub(crate) fn query_request(
        &self,
        desk: &Desk,
        t: &Tab,
        host: Host,
        field: &Entity<EditorState>,
        linked: bool,
        reader: Option<(&[ReadingLine], &Arc<vault::ReadingSources>)>,
        name: &str,
        a: &Value,
        cx: &App,
    ) -> Result<QueryAction, &'static str> {
        let read = name == "desktop_query_blocks";
        let mode = if reader.is_some() { "reading" } else { "live" };
        if reader.is_none() {
            if !desk.live_in_host(host) {
                return Err("Use Reading or Live Preview");
            }
            let (queries, mask) = desk.current_queries(host, cx)?;
            if mask != 0
                && !self
                    .live
                    .as_ref()
                    .is_some_and(|(stamp, m)| stamp.ptr_eq(&Arc::downgrade(&queries)) && mask == *m)
            {
                return Err("Wait for query blocks to refresh");
            }
            if mask == 0 && !self.rows.is_empty() {
                return Err("Wait for query blocks to refresh");
            }
        } else if self.live.is_some() {
            return Err("Wait for reader refresh");
        }
        if !self.rows.is_empty()
            && (self.owner != t.n.path
                || !self.source.ptr_eq(&Arc::downgrade(&desk.v))
                || self.excluded != desk.workspace.search.excluded)
        {
            return Err("Wait for search settings to refresh");
        }
        let mut blocks = Vec::new();
        for (&row, id) in self.rows.iter().take(vault::bases::LiveQuery::MAX_BLOCKS) {
            let from = reader
                .and_then(|(rows, _)| rows.get(row)?.origin.as_ref())
                .map_or(t.n.path.as_str(), |origin| origin.path.as_str());
            let slot = match id {
                Err(error) => {
                    let invalid = self.invalid.get(&row);
                    if let (Some(q), Some((rows, _))) = (invalid, reader) {
                        let header = rows
                            .get(row)
                            .and_then(|line| line.code.as_ref()?.header.as_ref())
                            .ok_or("Reader query changed")?;
                        if header.language != "query" || !Arc::ptr_eq(&header.contents, &q.contents)
                        {
                            return Err("Reader query changed");
                        }
                    }
                    blocks.push(json!({"row":row,"from":from,"error":error,"pending":false,
                        "errorRange":invalid.map(InvalidQuery::range),
                        "queryBytes":invalid.map(|q|q.contents.trim().len()),
                        "needsNewline":invalid.is_some_and(|q|q.contents.is_empty())}));
                    continue;
                }
                Ok(i) => &self.slots[*i],
            };
            if let Some((rows, _)) = reader
                && rows
                    .get(row)
                    .and_then(|line| line.code.as_ref()?.header.as_ref()?.query()?.ok())
                    != Some(slot.query.as_str())
            {
                return Err("Reader query changed");
            }
            let r = slot.result.as_ref();
            let scroll = self.scrolls.get(&row);
            let menu = self.copy.as_ref().filter(|m| m.row == row);
            blocks.push(json!({"y":scroll.map(|s|-f32::from(s.offset().y)),"maxY":scroll.map(|s|f32::from(s.max_offset().y)),"row":row,"from":from,"slot":id.as_ref().ok(),"query":slot.query.chars().take(256).collect::<String>(),
                "queryTruncated":slot.query.chars().nth(256).is_some(),"pending":r.is_none(),"error":r.and_then(|r|r.error),
                "errorRange":r.and_then(|r|r.error_range(&slot.query)),
                "canBookmark":desk.workspace.bookmarks_enabled,"bookmarked":desk.workspace.targets.contains(&vault::Bookmark::Search{term:slot.query.clone(),case_sensitive:false}),
                "explain":slot.explanation.is_some(),"copyMenu":menu.is_some(),"copyReady":menu.is_some_and(|m|m.results.as_ref().is_some_and(|r|r.files > 0)),"copyChanged":menu.is_some_and(|m|m.changed()),
                "extended":slot.extended,"loadingGroup":slot.loading_group(),"excerptError":slot.excerpt_error,"order":slot.order,"sortMenu":self.sort_menu==Some(row),"foldableFiles":r.map(|r|r.groups.iter().filter(|g|!g.lines.is_empty()).count()),"collapsedFiles":self.folded.get(&row).map_or(0,|p|p.len()),
                "files":r.map(|r|r.files),"matches":r.map(|r|r.total),"fileOffset":slot.offset,
                "previous":slot.offset>=SIZE,"next":r.is_some_and(|r|slot.offset+SIZE<r.files)}));
        }
        // A result or excerpt replacement advances its slot revision. Avoid
        // formatting every hit in every block on the UI thread for each command.
        let versions = self.slots.iter().map(|s| s.revision).collect::<Vec<_>>();
        let token = digest_hex(&format!(
            "{:?}/{mode}/{:?}/{:p}/{}/{versions:?}/{}",
            (t.e.entity_id(), field.entity_id(), &t.n.rev),
            reader.map(|(_, sources)| Arc::as_ptr(sources)),
            Arc::as_ptr(&self.generation),
            digest_hex(&t.e.read(cx).value()),
            json!([
                blocks,
                self.folded,
                desk.document_pane_signature(),
                desk.workspace.links.markdown,
                desk.appearance.language.key(),
                self.copy
                    .as_ref()
                    .and_then(|menu| menu.results.as_ref()?.path_digest)
            ])
        ));
        if a.get("token").is_some() && a["token"] != token {
            return Err("Search changed. Refresh desktop_query_blocks");
        }
        let requested = a["section"]
            .as_str()
            .and_then(search_panel::MatchPart::parse);
        let menu = read && a["section"] == "resultMenu";
        if menu {
            crate::mcp_session::check_parameters(a, &["view", "section", "row", "group", "hit"])?;
            if a.get("row").is_none() {
                return Err("Select a current query row");
            }
        }
        let full = read && requested.is_some();
        let query_text = read && a["section"] == "queryText";
        if query_text
            && (a.get("row").is_none()
                || ["limit", "itemOffset", "format"]
                    .iter()
                    .any(|k| a.get(*k).is_some()))
        {
            return Err("Use row, token, optional offset and chunkBytes");
        }
        if !query_text
            && !menu
            && (a.get("section").is_some() || a.get("chunkBytes").is_some())
            && !full
        {
            return Err("Use a match, fragment link or queryText section for chunked reads");
        }
        if full
            && (a.get("row").is_none()
                || a.get("format").is_some()
                || a.get("limit").is_some()
                || a.get("itemOffset").is_some())
        {
            return Err("Use row, group, path, hit, token, optional offset and chunkBytes");
        }
        if read && a.get("format").is_some() && a.get("row").is_none() {
            return Err("Supply row and token for a clipboard preview");
        }
        if read && a.get("row").is_none() {
            let offset = a["offset"].as_u64().unwrap_or(0) as usize;
            let limit = a["limit"].as_u64().unwrap_or(16).clamp(1, 64) as usize;
            let total = blocks.len();
            if offset > total {
                return Err("Offset exceeds query block count");
            }
            if (offset > 0 || a.get("itemOffset").is_some()) && a["token"] != token {
                return Err("Supply the token from the first block page");
            }
            let (page, next) = record_page(
                a,
                offset,
                total,
                blocks.into_iter().skip(offset).take(limit),
            )?;
            return Ok(QueryAction::Read(
                json!({"note":t.n.path,"mode":mode,"linked":linked,"token":token,"blocks":page,
                    "total":total,"offset":offset,"nextOffset":next,"truncated":self.rows.len()>total,
                    "blockLimit":vault::bases::LiveQuery::MAX_BLOCKS,"queryLimit":vault::bases::LiveQuery::MAX_BLOCKS,"pageSize":SIZE}),
            ));
        }
        if a["token"] != token {
            return Err("Supply token from desktop_query_blocks");
        }
        let row = a["row"].as_u64().ok_or("Missing row")? as usize;
        let block = blocks
            .into_iter()
            .find(|b| b["row"] == row)
            .ok_or("Query unavailable")?;
        if let Some((_, sources)) = reader
            && !desk.current_link_origin(
                &t.n.path,
                block["from"].as_str().ok_or("Missing origin")?,
                sources,
                cx,
            )
        {
            return Err("Embedded note changed");
        }
        let op = if full || menu {
            "readMatch"
        } else if read {
            ""
        } else {
            a["operation"].as_str().unwrap_or_default()
        };
        if op != "copyResult" && a.get("part").is_some() {
            return Err("Only copyResult accepts part");
        }
        if op != "open" && a.get("separate").is_some() {
            return Err("Only open accepts separate");
        }
        if !matches!(
            op,
            "copyResult"
                | "readMatch"
                | "open"
                | "right"
                | "down"
                | "window"
                | "preview"
                | "collapse"
                | "expand"
                | "nextMatches"
                | "previousMatches"
        ) && ["path", "group", "hit"].iter().any(|k| a.get(*k).is_some())
        {
            return Err("Unexpected query target");
        }
        if op != "sort" && a.get("order").is_some() {
            return Err("Only sort accepts order");
        }
        if op != "scroll" && a.get("y").is_some() {
            return Err("Only scroll accepts y");
        }
        if !read && op == "reveal" {
            return Ok(QueryAction::Reveal(row));
        }
        if query_text {
            let text = if let Some(invalid) = self.invalid.get(&row) {
                invalid.contents.trim()
            } else {
                let id = self.rows[&row]
                    .as_ref()
                    .map_err(|_| "Invalid query block")?;
                self.slots[*id].query.trim()
            };
            return crate::search_navigation::MatchRead::text_page(text, a, None)
                .map(QueryAction::Read);
        }
        if let Some(invalid) = self.invalid.get(&row) {
            if read && !full && !menu && a.get("format").is_none() {
                return Ok(QueryAction::Read(json!({"token":token,"block":block,
                    "items":[],"nextOffset":null,"total":0})));
            }
            if !read && matches!(op, "selectError" | "selectQuery") {
                return Ok(QueryAction::SelectSource(
                    op == "selectError",
                    row,
                    self.token(),
                    Arc::downgrade(&invalid.version),
                ));
            }
            return Err("Correct the empty or oversized query first");
        }
        let id = *self.rows[&row]
            .as_ref()
            .map_err(|_| "Invalid query block")?;
        let slot = &self.slots[id];
        if !read && op == "selectQuery" {
            return Ok(QueryAction::SelectSource(
                false,
                row,
                self.token(),
                Arc::downgrade(&slot.version),
            ));
        }
        if !read && op == "copyQuery" {
            return Ok(QueryAction::Control(id, ResultControl::CopyQuery));
        }
        let r = slot.result.as_ref().ok_or("Wait for results")?;
        let key = MatchKey {
            host,
            row,
            revision: slot.revision,
        };
        if full || menu || op == "copyResult" {
            if slot.loading_group().is_some() || r.error.is_some() {
                return Err("Wait for current query results");
            }
            let i = a["group"].as_u64().ok_or("Missing group")? as usize;
            let group = r
                .groups
                .get(i)
                .filter(|g| a["path"] == g.path)
                .ok_or("Check group and path")?;
            let hit = if let Some(value) = a.get("hit") {
                if self.collapsed(row, &group.path) {
                    return Err("Expand the group first");
                }
                let index = value.as_u64().ok_or("Expected a page-local hit index")? as usize;
                Some(group.lines.get(index).ok_or("Unknown hit")?)
            } else {
                None
            };
            if menu {
                return Ok(QueryAction::Read(
                    json!({"token":token,"section":"resultMenu",
                    "row":row,"group":i,"path":group.path,"hit":a["hit"],
                    "items":desk.describe_result_menu(&group.path, hit, search_panel::ResultPanel::Query)}),
                ));
            }
            let part = a["part"].as_str().and_then(search_panel::MatchPart::parse);
            if full || part.is_some() {
                if a.get("chunkBytes")
                    .is_some_and(|v| !v.as_u64().is_some_and(|n| (4..=49152).contains(&n)))
                    || a.get("offset").is_some_and(|v| !v.is_u64())
                {
                    return Err("Supply a UTF-8 byte offset and chunkBytes between 4 and 49152");
                }
                let hit = hit
                    .filter(|h| h.match_bytes() > 0)
                    .ok_or("Select a nonempty match")?;
                let version = Arc::downgrade(&slot.version);
                if full {
                    if requested.is_none_or(|part| part.needs_note())
                        && !desk.v.contains_note(&group.path)
                    {
                        return Err("Select a Markdown match");
                    }
                    return Ok(QueryAction::ReadMatch(
                        key,
                        version,
                        group.path.clone(),
                        hit.clone(),
                    ));
                }
                let part = part.ok_or("Missing part")?;
                if part.needs_note() && hit.canvas.is_some() {
                    return Err("Select a Markdown match");
                }
                return Ok(QueryAction::Checked(
                    key,
                    version,
                    group.path.clone(),
                    hit.clone(),
                    part,
                ));
            }
            let part = a["part"].as_str().ok_or("Missing part")?;
            return search_panel::copy_result(&desk.v, &group.path, hit, part)
                .map(QueryAction::CopyResult)
                .ok_or("Check the requested part and hit");
        }
        if read {
            let offset = a["offset"].as_u64().unwrap_or(0) as usize;
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            if let Some(key) = a.get("format") {
                let format = vault::SearchCopy::ALL
                    .into_iter()
                    .find(|f| key == f.id())
                    .ok_or("Unknown copy format")?;
                let list = self
                    .copy
                    .as_ref()
                    .filter(|menu| menu.row == row)
                    .and_then(|menu| menu.results.as_ref())
                    .ok_or("Open the copy menu and wait for copyReady")?;
                let total = list.paths.len();
                if offset > total || total != list.files || list.error.is_some() {
                    return Err("Refresh the complete result list and check offset");
                }
                let previews = list.copy_page(&desk.v, format, offset, limit);
                let records = list
                    .paths
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .zip(previews)
                    .map(|(path, text)| json!({"path":path,"copyText":text}));
                let (items, next) = record_page(a, offset, total, records)?;
                return Ok(QueryAction::Read(json!({
                    "note":t.n.path,"mode":mode,"token":token,"row":row,"format":format.id(),
                    "items":items,"total":total,"offset":offset,"nextOffset":next
                })));
            }
            let groups=r.groups.iter().enumerate().skip(offset).take(limit).map(|(i,g)|{
                let hits=g.lines.iter().enumerate().map(|(k,h)|{
                    let canvas=match &h.canvas{
                        Some(vault::CanvasMatch::Node(id))=>json!({"node":id}),
                        Some(vault::CanvasMatch::Edge(id))=>json!({"edge":id}),
                        None=>Value::Null
                    };
                    json!({"hit":k,"row":h.row,"matchBytes":h.match_bytes(),"highlightClipped":h.match_bytes()>h.matched.len(),"before":h.before,"matched":h.matched,"after":h.after,"canvas":canvas})
                }).collect::<Vec<_>>();
                json!({"group":i,"path":g.path,"canOpenTab":desk.can_open_document_tab(&g.path),"tabBehavior":desk.document_tab_behavior(&g.path),"canSplit":desk.can_split_document(&g.path),"canOpenWindow":desk.tree_window_available(&g.path),"foldable":!g.lines.is_empty(),"collapsed":self.collapsed(row,&g.path),"canPreview":desk.workspace.page_preview && desk.previewable_file(&g.path),"count":g.count,"lineOffset":g.line_offset,"previousLines":g.line_offset>0,"moreLines":g.more_lines,"hits":hits})
            });
            let (items, next) = record_page(a, offset, r.groups.len(), groups)?;
            return Ok(QueryAction::Read(
                json!({"token":token,"block":block,"lastMatchCopy":desk.search_panel.match_copy.as_ref().and_then(|job|job.block_record(key)),"query":slot.query,"explanation":slot.explanation.as_ref().map(|(ru,en)|desk.appearance.language.text(ru,en)),"items":items,"nextOffset":next,"total":r.groups.len()}),
            ));
        }
        match op {
            "selectError" if r.error_range(&slot.query).is_some() => Ok(QueryAction::SelectSource(
                true,
                row,
                self.token(),
                Arc::downgrade(&slot.version),
            )),
            "sort" if r.error.is_none() => Ok(QueryAction::Sort(
                row,
                Some(serde_json::from_value(a["order"].clone()).map_err(|_| "Invalid sort order")?),
            )),
            "bookmark" if r.error.is_none() && desk.workspace.bookmarks_enabled => {
                Ok(QueryAction::Control(id, ResultControl::Bookmark))
            }
            "toggleExplain" if r.error.is_none() => {
                Ok(QueryAction::Control(id, ResultControl::Explain))
            }
            "copyUri" | "copyObsidianUri" if r.error.is_none() => Ok(QueryAction::Control(
                id,
                ResultControl::CopyUri(op == "copyObsidianUri"),
            )),
            "toggleCopy"
            | "copyPaths"
            | "copyAbsolutePaths"
            | "copyUris"
            | "copyObsidianUris"
            | "copyLinks"
            | "copyMarkdown"
            | "copyNumberedWiki"
            | "copyNumberedMarkdown"
            | "copyPlainWiki"
            | "copyPlainMarkdown"
            | "copyBulletPaths"
            | "copyNumberedPaths"
                if r.error.is_none() && (op == "toggleCopy" || r.files > 0) =>
            {
                let format = match op {
                    "copyPlainWiki" => Some(vault::SearchCopy::PlainWiki),
                    "copyPlainMarkdown" => Some(vault::SearchCopy::PlainMarkdown),
                    "copyBulletPaths" => Some(vault::SearchCopy::BulletPaths),
                    "copyNumberedPaths" => Some(vault::SearchCopy::NumberedPaths),
                    "copyPaths" => Some(vault::SearchCopy::Paths),
                    "copyAbsolutePaths" => Some(vault::SearchCopy::Absolute),
                    "copyUris" => Some(vault::SearchCopy::Uris),
                    "copyObsidianUris" => Some(vault::SearchCopy::ObsidianUris),
                    "copyLinks" => Some(vault::SearchCopy::Wiki),
                    "copyMarkdown" => Some(vault::SearchCopy::Markdown),
                    "copyNumberedWiki" => Some(vault::SearchCopy::NumberedWiki),
                    "copyNumberedMarkdown" => Some(vault::SearchCopy::NumberedMarkdown),
                    _ => None,
                };
                Ok(QueryAction::Control(id, ResultControl::Copy(row, format)))
            }
            "toggleContext" if r.error.is_none() => {
                Ok(QueryAction::Control(id, ResultControl::Context))
            }
            "openSearch" if r.error.is_none() => {
                Ok(QueryAction::Control(id, ResultControl::Sidebar))
            }
            "nextMatches" | "previousMatches" if r.error.is_none() => {
                let i = a["group"].as_u64().ok_or("Missing group")? as usize;
                if a.get("hit").is_some()
                    || !r
                        .groups
                        .get(i)
                        .is_some_and(|g| a["path"] == g.path && !self.collapsed(row, &g.path))
                {
                    return Err("Supply expanded group and exact path without hit");
                }
                Ok(QueryAction::Control(
                    id,
                    ResultControl::Excerpts(i, op == "nextMatches"),
                ))
            }
            "toggleSort" if r.error.is_none() => Ok(QueryAction::Sort(row, None)),
            "scroll" => {
                let scroll = self
                    .scrolls
                    .get(&row)
                    .ok_or("Scroll requires Live Preview")?;
                let y = a["y"].as_u64().ok_or("Missing y")?;
                Ok(QueryAction::Scroll(scroll.clone(), px(y as f32)))
            }
            "collapse" | "expand" => {
                if a.get("hit").is_some() {
                    return Err("Folding requires a file, not a hit");
                }
                let i = a["group"].as_u64().ok_or("Missing group")? as usize;
                let group = r
                    .groups
                    .get(i)
                    .filter(|g| a["path"] == g.path && !g.lines.is_empty())
                    .ok_or("Check group, path and foldable")?;
                Ok(QueryAction::Fold(
                    row,
                    Some(group.path.clone()),
                    op == "collapse",
                ))
            }
            "collapseAll" | "expandAll" if r.groups.iter().any(|g| !g.lines.is_empty()) => {
                Ok(QueryAction::Fold(row, None, op == "collapseAll"))
            }
            "refresh" => Ok(QueryAction::Page(id, slot.offset)),
            "previous" if slot.offset >= SIZE => Ok(QueryAction::Page(id, slot.offset - SIZE)),
            "next" if slot.offset + SIZE < r.files => Ok(QueryAction::Page(id, slot.offset + SIZE)),
            "open" | "right" | "down" | "window" | "preview" => {
                let i = a["group"].as_u64().ok_or("Missing group")? as usize;
                let group = r
                    .groups
                    .get(i)
                    .filter(|g| a["path"] == g.path)
                    .ok_or("Check group and path")?;
                if a["separate"] == true && !desk.can_open_document_tab(&group.path)
                    || matches!(op, "right" | "down") && !desk.can_split_document(&group.path)
                    || op == "window" && !desk.tree_window_available(&group.path)
                {
                    return Err("Destination unavailable for this search result");
                }
                if a.get("hit").is_some() && a["hit"].as_u64().is_none() {
                    return Err("Expected a nonnegative hit index");
                }
                let hit = match a["hit"].as_u64() {
                    Some(_) if self.collapsed(row, &group.path) => {
                        return Err("Expand the group first");
                    }
                    Some(k) => Some(group.lines.get(k as usize).ok_or("Unknown hit")?.clone()),
                    None => None,
                };
                if op == "preview" {
                    return Ok(QueryAction::Preview(
                        group.path.clone(),
                        hit.map(|h| h.row),
                        Arc::downgrade(&slot.version),
                    ));
                }
                Ok(QueryAction::Open {
                    path: group.path.clone(),
                    hit,
                    opening: match op {
                        "window" => SearchOpen::WINDOW,
                        "right" | "down" => SearchOpen::split(op == "down"),
                        _ if a["separate"] == true => SearchOpen::Duplicate,
                        _ => SearchOpen::Current,
                    },
                    version: Arc::downgrade(&slot.version),
                })
            }
            _ => Err("Query action unavailable"),
        }
    }
}
