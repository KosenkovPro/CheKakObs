use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(super) fn formula_catalog(doc: &Document, a: &Value, mut reply: Value) -> Reply {
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    let catalog = doc
        .formula_catalog()
        .map_err(|_| "Unsupported formula definitions")?;
    let query = match a.get("filter") {
        None => "",
        Some(v) => v.as_str().ok_or("Expected a formula filter")?,
    };
    let focus = a
        .get("formulaName")
        .map(|v| v.as_str().ok_or("Expected exact formula name"))
        .transpose()?;
    let issues = match a.get("issuesOnly") {
        None => false,
        Some(v) => v.as_bool().ok_or("Expected boolean issuesOnly")?,
    };
    if focus.is_some() && (a.get("filter").is_some() || a.get("issuesOnly").is_some()) {
        return Err("Specify filter/issue criteria or formulaName");
    }
    let snapshot = mcp_session::digest_hex(
        &json!([
            "formulas",
            reply["token"],
            a["row"],
            a["view"],
            query,
            focus,
            issues
        ])
        .to_string(),
    );
    let continuing = offset > 0 || a.get("itemOffset").is_some();
    if (a.get("snapshot").is_some()
        || (continuing && (focus.is_some() || !query.is_empty() || issues)))
        && a["snapshot"] != snapshot
    {
        return Err("Formula query changed. Restart at offset zero.");
    }
    let matches = if let Some(name) = focus {
        vec![
            catalog
                .entries
                .get_key_value(name)
                .ok_or("Unknown formula")?,
        ]
    } else {
        catalog
            .matching(query)
            .filter(|(_, info)| !issues || info.has_issue())
            .collect::<Vec<_>>()
    };
    let total = matches.len();
    if offset > total {
        return Err("Invalid formula offset");
    }
    let limit = a["limit"].as_u64().unwrap_or(25) as usize;
    let records = matches
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(name, info)| {
            let mut record = json!(info);
            record["name"] = json!(name);
            record["key"] = json!(format!("formula.{name}"));
            if focus.is_some() {
                record["affectedViews"] = json!(catalog.affected(name));
            }
            record
        });
    let (items, next) = mcp_session::record_page(a, offset, total, records)?;
    reply["section"] = json!("formulas");
    reply["snapshot"] = json!(snapshot);
    reply["total"] = json!(total);
    reply["items"] = json!(items);
    reply["nextOffset"] = json!(next);
    reply["incomplete"] = json!(catalog.incomplete);
    Ok(reply)
}

pub(super) fn formula_suggestions(
    doc: &Document,
    index: usize,
    a: &Value,
    mut reply: Value,
) -> Reply {
    if a.get("filter").is_some() || a.get("issuesOnly").is_some() {
        return Err("Supply expression instead of a formula filter");
    }
    let source = a["expression"].as_str().ok_or("Missing expression")?;
    let cursor = match a.get("cursor") {
        None => source.len(),
        Some(n) => n
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("Expected UTF-8 byte cursor")?,
    };
    let current = a["formulaName"].as_str();
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    // The owner token covers all blocks on a page. Also bind the cursor
    // to the chosen block so a second table cannot reuse a previous page.
    let snapshot = mcp_session::digest_hex(
        &json!([reply["token"], a["row"], source, cursor, current]).to_string(),
    );
    if (offset > 0 || a.get("itemOffset").is_some() || a.get("snapshot").is_some())
        && a["snapshot"] != snapshot
    {
        return Err("Suggestions changed. Restart at offset zero");
    }
    let columns = doc
        .columns_at(&index)
        .map_err(|_| "Cannot read Base columns")?;
    let suggestions = doc
        .formula_catalog()
        .map_err(|_| "Cannot read Base formulas")?
        .suggestions(&columns, source, cursor, current)
        .map_err(|_| "Check formula size and UTF-8 cursor boundary")?;
    let total = suggestions.len();
    if offset > total {
        return Err("Suggestion offset out of bounds");
    }
    let limit = a["limit"].as_u64().unwrap_or(32).clamp(1, 100) as usize;
    let records = suggestions
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|item| json!(item));
    let (items, next) = mcp_session::record_page(a, offset, total, records)?;
    reply["section"] = json!("suggestions");
    reply["snapshot"] = json!(snapshot);
    reply["total"] = json!(total);
    reply["items"] = Value::Array(items);
    reply["nextOffset"] = json!(next);
    Ok(reply)
}

pub(super) fn moved_order(view: &View, a: &Value) -> Result<Vec<String>, &'static str> {
    let key = a["property"]
        .as_str()
        .ok_or("Supply exact property from columnKeys")?;
    let to = a["index"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or("Missing destination index")?;
    let doc = view
        .data
        .as_ref()
        .and_then(|d| d.as_ref().ok())
        .ok_or("Refresh the view")?;
    let table = doc
        .table
        .as_ref()
        .ok()
        .filter(|t| t.presentation == Presentation::Table)
        .ok_or("Choose a table")?;
    let mut keys = doc
        .columns_at(&view.index)
        .map_err(|_| "Cannot read column order")?
        .order;
    if keys.len() != table.headers.len()
        || keys
            .iter()
            .enumerate()
            .any(|(i, k)| table.column_key(i) != Some(k.as_str()))
    {
        return Err("Refresh the table and check columnKeys");
    }
    let from = keys
        .iter()
        .position(|k| k == key)
        .ok_or("Unknown property")?;
    if to >= keys.len() || to == from || keys.iter().filter(|k| *k == key).count() != 1 {
        return Err("Choose a unique property and a different valid destination index");
    }
    let moved = keys.remove(from);
    keys.insert(to, moved);
    Ok(keys)
}

pub(super) fn display_names(
    a: &Value,
) -> Result<std::collections::BTreeMap<String, String>, &'static str> {
    let mut names = std::collections::BTreeMap::new();
    if let Some(raw) = a.get("displayNamesJson") {
        let pairs: Vec<(String, String)> =
            serde_json::from_str(raw.as_str().ok_or("Expected displayNamesJson text")?)
                .map_err(|_| "Expected JSON array of [key, title] pairs")?;
        for (key, title) in pairs {
            if names.insert(key, title).is_some() {
                return Err("Duplicate display name key");
            }
        }
    }
    Ok(names)
}

pub(super) fn appearance_settings(style: vault::bases::Appearance) -> Value {
    match style.presentation {
        Presentation::Table => Value::Null,
        Presentation::Cards {
            width,
            aspect,
            contain,
        } => {
            json!({"cardWidth":width,"aspectPercent":aspect*100.0,"contain":contain,"image":style.image})
        }
        Presentation::List {
            marker,
            indent,
            separator,
        } => {
            json!({"marker":match marker {Marker::Bullet=>"bullets",Marker::Number=>"numbers",Marker::None=>"none"},"indent":indent,"separator":separator})
        }
    }
}
pub(super) fn update_appearance(
    next: &mut vault::bases::Appearance,
    a: &Value,
    params: impl Fn(&[&str]) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    match &mut next.presentation {
        Presentation::Cards {
            width,
            aspect,
            contain,
        } => {
            params(&["cardWidth", "aspectPercent", "contain", "image"])?;
            if let Some(n) = a["cardWidth"].as_f64() {
                *width = n as f32;
            }
            if let Some(n) = a["aspectPercent"].as_f64() {
                *aspect = n as f32 / 100.;
            }
            if let Some(fit) = a["contain"].as_bool() {
                *contain = fit;
            }
            if let Some(image) = a["image"].as_str() {
                next.image = image.into();
            }
        }
        Presentation::List {
            marker,
            indent,
            separator,
        } => {
            params(&["marker", "indent", "separator"])?;
            if let Some(m) = a["marker"].as_str() {
                *marker = match m {
                    "bullets" => Marker::Bullet,
                    "numbers" => Marker::Number,
                    "none" => Marker::None,
                    _ => return Err("Unknown marker"),
                };
            }
            if let Some(flag) = a["indent"].as_bool() {
                *indent = flag;
            }
            if let Some(sep) = a["separator"].as_str() {
                *separator = sep.into();
            }
        }
        Presentation::Table => return Err("Choose a cards or list view"),
    }
    Ok(())
}

pub(super) fn update_filters(
    next: &mut vault::bases::Filters,
    a: &Value,
) -> Result<(), &'static str> {
    if a.get("commonJson").is_none() && a.get("localJson").is_none() {
        return Err("Supply commonJson or localJson");
    }
    for (key, value) in [
        ("commonJson", &mut next.common),
        ("localJson", &mut next.local),
    ] {
        if let Some(raw) = a.get(key) {
            *value = serde_json::from_str(raw.as_str().ok_or("Expected filter JSON text")?)
                .map_err(|_| "Invalid filter JSON")?;
        }
    }
    Ok(())
}

pub(super) fn update_grouping(
    next: &mut vault::bases::Grouping,
    a: &Value,
    legacy_zero: bool,
) -> Result<(), &'static str> {
    if let Some(property) = a.get("property") {
        let key = property.as_str().ok_or("Expected a property key")?;
        if key != next.property {
            next.property = key.to_owned();
            next.descending = false;
            next.order = None;
        }
    }
    if let Some(desc) = a.get("descending") {
        next.descending = desc.as_bool().ok_or("Expected boolean descending")?;
    }
    if let Some(raw) = a.get("orderJson") {
        next.order = serde_json::from_str(raw.as_str().ok_or("Expected orderJson")?)
            .map_err(|_| "Expected JSON array or null")?;
    }
    let clear = a
        .get("clearLimit")
        .map(|v| v.as_bool().ok_or("Expected boolean clearLimit"))
        .transpose()?;
    if clear == Some(true) {
        if a.get("rowLimit").is_some() {
            return Err("Omit rowLimit with clearLimit");
        }
        next.limit = None;
    } else if let Some(n) = a.get("rowLimit") {
        next.limit = Some(
            n.as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("Expected a nonnegative row limit")?,
        );
    }
    // Older desktop_base_plan clients used zero to remove the limit.
    if legacy_zero && clear.is_none() && a["rowLimit"].as_u64() == Some(0) {
        next.limit = None;
    }
    if next.property.is_empty() && (next.descending || next.order.is_some()) {
        return Err("Choose a grouping key before direction or group order");
    }
    Ok(())
}

pub(super) fn summary_page(table: &vault::bases::Table, offset: usize, count: usize) -> Value {
    // Include a group spanning the start of this page and totals at zero on an empty table.
    if offset >= table.rows.len() && (offset != 0 || !table.rows.is_empty()) {
        return json!({});
    }
    let first = table
        .summaries
        .range(..=offset)
        .next_back()
        .map(|(i, _)| *i)
        .unwrap_or(offset);
    json!(
        table
            .summaries
            .range(first..offset.saturating_add(count.max(1)))
            .collect::<std::collections::BTreeMap<_, _>>()
    )
}

impl View {
    pub(super) fn mcp_columns(&self, doc: &Document, a: &Value, mut reply: Value) -> Reply {
        if ["filter", "snapshot", "formulaName", "issuesOnly"]
            .iter()
            .any(|key| a.get(*key).is_some())
        {
            return Err("Columns and sorting do not take search options");
        }
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let sort = a["section"] == "sort";
        let (columns, dirs) = if sort {
            doc.sorting_at(&self.index)
                .map_err(|_| "Cannot read saved sorting")?
        } else {
            (
                doc.columns_at(&self.index)
                    .map_err(|_| "Cannot read columns")?,
                Default::default(),
            )
        };
        let keys = columns
            .order
            .iter()
            .enumerate()
            .map(|(i, k)| (Some(i), k))
            .chain(
                columns
                    .titles
                    .keys()
                    .filter(|k| !columns.order.contains(k))
                    .map(|k| (None, k)),
            );
        let total = columns.order.len()
            + columns
                .titles
                .keys()
                .filter(|k| !columns.order.contains(k))
                .count();
        if offset > total {
            return Err("Invalid column offset");
        }
        let (items,next)=mcp_session::record_page(a,offset,total,keys.skip(offset).take(limit).map(|(position,key)|{
            let mut row=json!({"key":key,"title":columns.titles[key],"position":position,
                "customTitle":columns.custom_titles.get(key),"defaultTitle":vault::bases::Columns::default_title(key)});
            if sort{row["descending"]=json!(dirs.contains(key));}
            else if let Ok(table)=&doc.table && table.presentation==Presentation::Table
                && let Some(i)=position && table.column_key(i)==Some(key.as_str()){
                row["pixels"]=json!(table.widths.get(i));
                row["cellFormat"]=json!(self.column_format(table,i).id());
            }
            row
        }))?;
        reply["total"] = json!(total);
        reply["items"] = json!(items);
        reply["section"] = a["section"].clone();
        reply["nextOffset"] = json!(next);
        Ok(reply)
    }

    pub(super) fn mcp_summaries(&self, doc: &Document, a: &Value, mut reply: Value) -> Reply {
        if ["filter", "snapshot", "formulaName", "issuesOnly"]
            .iter()
            .any(|key| a.get(*key).is_some())
        {
            return Err("Summaries do not take search options");
        }
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        if a["section"] == "summaryDefinitions" {
            let definitions = doc
                .summary_definitions()
                .map_err(|_| "Cannot read summary definitions")?;
            let total = definitions.len();
            if offset > total {
                return Err("Invalid definition offset");
            }
            let (items, next) = mcp_session::record_page(
                a,
                offset,
                total,
                definitions.into_iter().skip(offset).take(limit),
            )?;
            reply["section"] = json!("summaryDefinitions");
            reply["items"] = json!(items);
            reply["nextOffset"] = json!(next);
            reply["totalDefinitions"] = json!(total);
            return Ok(reply);
        }
        let table = doc.table.as_ref().map_err(|_| "Table unavailable")?;
        let (rules, names) = doc
            .summary_options_at(self.index)
            .map_err(|_| "Choose a table view")?;
        let total = table.summaries.len();
        if offset > total {
            return Err("Invalid summary offset");
        }
        let records=table.summaries.iter().skip(offset).take(limit).map(|(&start,cells)| {
            json!({"start":start,"cells":cells,"groupState":self.group_state(table,start)})
        });
        let (items, next) = mcp_session::record_page(a, offset, total, records)?;
        reply["section"] = json!("summaries");
        reply["items"] = json!(items);
        reply["nextOffset"] = json!(next);
        reply["totalSummaries"] = json!(total);
        reply["columnKeys"] = json!(
            (0..table.headers.len())
                .map(|i| table.column_key(i))
                .collect::<Vec<_>>()
        );
        reply["summary"] = json!({"rules":rules,"definitions":names,"functions":rename::summaries::FUNCTIONS.map(|(k,_)|k)});
        Ok(reply)
    }

    pub(super) fn displayed_scroll(&self) -> &ScrollHandle {
        if self.source || matches!(&self.data, Some(Ok(d)) if d.table.is_err()) {
            &self.raw_scroll
        } else {
            &self.scroll
        }
    }

    pub(super) fn group_state(&self, table: &vault::bases::Table, i: usize) -> Value {
        let Some(range) = table.group_range(i) else {
            return Value::Null;
        };
        json!({"start":range.start,"count":range.len(),"collapsed":self.folds.hidden(table, i)})
    }

    pub(super) fn mcp_views(&self, doc: &Document, a: &Value, mut reply: Value) -> Reply {
        let filter = a
            .get("filter")
            .map_or(Ok(""), |v| v.as_str().ok_or("Expected view filter"))?;
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let issues_only = match a.get("issuesOnly") {
            Some(value) => value.as_bool().ok_or("issuesOnly must be boolean")?,
            None => false,
        };
        let snapshot = mcp_session::digest_hex(
            &json!(["views", reply["token"], a["row"], filter, issues_only]).to_string(),
        );
        if (a.get("snapshot").is_some()
            || ((issues_only || !filter.is_empty())
                && (offset > 0 || a.get("itemOffset").is_some())))
            && a["snapshot"] != snapshot
        {
            return Err("View search changed. Restart at offset zero");
        }
        let query = find::Query::new(filter);
        let mut indices = query.views(doc);
        if issues_only {
            indices.retain(|&i| doc.view_issue(i).is_some());
        }
        reply["issuesOnly"] = json!(issues_only);
        let repeated = repeated_views(doc);
        let total = indices.len();
        if offset > total {
            return Err("View offset out of range");
        }
        let records = indices.into_iter().skip(offset).take(limit).map(|i| {
            let name = &doc.views[i];
            json!({"viewIndex":i,"name":name,"kind":doc.view_kind(i),"kindSupported":doc.supported_view_kind(i),"viewIssue":doc.view_issue(i),"duplicateName":repeated.contains(name.as_str()),"active":i==self.index,"matches":query.spans(name)})
        });
        let (items, next) = mcp_session::record_page(a, offset, total, records)?;
        if let Some(fields) = reply.as_object_mut() {
            fields.remove("views");
        }
        reply["section"] = json!("views");
        reply["snapshot"] = json!(snapshot);
        reply["viewCount"] = json!(doc.views.len());
        reply["total"] = json!(total);
        reply["items"] = json!(items);
        reply["nextOffset"] = json!(next);
        Ok(reply)
    }

    pub(super) fn mcp_rows(&self, doc: &Document, a: &Value, mut reply: Value) -> Reply {
        let table = doc.table.as_ref().map_err(|_| "Table unavailable")?;
        let filter = a
            .get("filter")
            .map_or(Ok(""), |v| v.as_str().ok_or("Expected row filter"))?;
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let snapshot =
            mcp_session::digest_hex(&json!([reply["token"], a["row"], filter]).to_string());
        if (offset > 0 || a.get("itemOffset").is_some() || a.get("snapshot").is_some())
            && a["snapshot"] != snapshot
        {
            return Err("Row search changed. Restart at offset zero");
        }
        let query = find::RowQuery::new(filter, doc);
        let indices = query.rows(doc);
        let total = indices.len();
        if offset > total {
            return Err("Row offset out of range");
        }
        let records = indices.into_iter().skip(offset).take(limit).map(|index| {
            let r = &table.rows[index];
            let mut hits = query.row_hits(r);
            let more = hits.len() > 64;
            hits.truncate(64);
            json!({"index":index,"page":index/PAGE,"path":r.path,"group":r.group,"groupState":self.group_state(table,index),"cells":r.cells,"displayOverrides":self.cell_overrides(table,r),"propertyPresent":(0..r.cells.len()).map(|i|r.property_present(i)).collect::<Vec<_>>(),"cellLinks":r.link_cells,"imageCells":r.image_cells,"iconCells":r.icon_cells,"groupIcons":r.group_icons,"htmlCells":r.html_cells,"groupHtml":r.group_html,"cover":cards::describe_cover(r),"matches":hits,"matchingColumns":query.matching_columns(r),"matchesTruncated":more})
        });
        let (items, next) = mcp_session::record_page(a, offset, total, records)?;
        reply["section"] = json!("rows");
        reply["snapshot"] = json!(snapshot);
        reply["headers"] = json!(table.headers);
        reply["cellFormats"] = json!(
            (0..table.headers.len())
                .map(|i| self.column_format(table, i).id())
                .collect::<Vec<_>>()
        );
        reply["columnKeys"] = json!(
            (0..table.headers.len())
                .map(|i| table.column_key(i))
                .collect::<Vec<_>>()
        );
        reply["filterError"] = json!(query.issue.map(find::Issue::code));
        reply["propertyNames"] = json!(
            (0..table.headers.len())
                .map(|i| table.property_name(i))
                .collect::<Vec<_>>()
        );
        reply["columnPrefixes"] = json!(
            (0..table.headers.len())
                .map(|i| find::column_prefix(table, i))
                .collect::<Vec<_>>()
        );
        reply["items"] = json!(items);
        reply["total"] = json!(total);
        reply["nextOffset"] = json!(next);
        Ok(reply)
    }
}

impl Desk {
    pub(crate) fn mcp_base(
        &mut self,
        pending: &mut Option<FileRequest>,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let navigate = name == "desktop_base_navigate";
        if !self.workspace.bases
            || (navigate && (self.zoom.is_some() || self.mcp_dialog_open() || self.jump_busy(cx)))
        {
            return Err("Bases disabled or workspace busy");
        }
        let v = self
            .base
            .as_mut()
            .filter(|v| a["path"] == v.path)
            .ok_or("Focus the requested base first")?;
        let doc = v
            .data
            .as_ref()
            .ok_or("Base loading")?
            .as_ref()
            .map_err(|_| "Base unavailable")?;
        let revision = doc.file_revision().ok_or("Standalone base required")?;
        let token = v.mcp_token(revision);
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (navigate || offset > 0 || a.get("itemOffset").is_some() || a.get("token").is_some())
            && a["token"] != token
        {
            return Err("Base changed. Restart desktop_base at offset zero");
        }
        if !navigate {
            if a["section"] == "suggestions" {
                return formula_suggestions(
                    doc,
                    v.index,
                    a,
                    json!({
                        "path":v.path, "revision":revision, "token":token
                    }),
                );
            }
            if a.get("cursor").is_some() || a.get("expression").is_some() {
                return Err("Use section=suggestions for expression and cursor");
            }
            if let Some(scope) = CsvScope::read(a) {
                if a["token"] != token {
                    return Err("Supply token from desktop_base");
                }
                return self.csv_downloads.page(v, &self.v, scope, a, cx);
            }
            let scroll = v.displayed_scroll();
            let pos = scroll.offset();
            let max = scroll.max_offset();
            let mut answer = json!({"randomSample":v.random_sample(),"tableHeader":v.header_state(),"customDisplay":v.custom_display(),"csvFormatted":v.csv_formatted(),"csvSeparator":v.csv_separator.name(),"csvExport":v.csv_status(),"path":v.path,"revision":revision,"token":token,"interruptedRange":v.interrupted_range,"propertyHistory":self.property_steps.state(&v.path,doc),"selection":v.range_state(),"linkPanel":v.link_panel(),"viewIndex":v.index,"viewKind":doc.view_kind(v.index),"kindSupported":doc.supported_view_kind(v.index),"views":doc.views,"linkName":doc.link_name(),
                "x":-f32::from(pos.x),"y":-f32::from(pos.y),"maxX":f32::from(max.x),"maxY":f32::from(max.y),
                "cardLayout":v.card_metrics(),"search":v.search_state(doc),"found":v.found,"hiddenRows":v.folds.hidden_rows,"page":v.offset/PAGE,"pageSize":PAGE,"sourceVisible":v.source,"checking":v.checking,"rowsPending":v.row_writes.pending(),"externalChange":v.external.is_some(),
                "sort":v.sort.map(|(column,descending)|json!({"column":column,"descending":descending}))});
            answer["viewIssue"] = json!(doc.view_issue(v.index));
            answer["cellConflict"] = json!(v.cell.as_ref().is_some_and(|cell| cell.conflict));
            if let Some(section) = a.get("section") {
                if section == "columns" || section == "sort" {
                    return v.mcp_columns(doc, a, answer);
                }
                if section == "summaries" || section == "summaryDefinitions" {
                    return v.mcp_summaries(doc, a, answer);
                }
                if section == "source" {
                    if ["filter", "snapshot", "formulaName", "issuesOnly"]
                        .iter()
                        .any(|key| a.get(*key).is_some())
                    {
                        return Err("Source does not take search options");
                    }
                    if offset > 1 {
                        return Err("Invalid source offset");
                    }
                    let (items, next) = mcp_session::record_page(
                        a,
                        offset,
                        1,
                        std::iter::once(json!({"source":doc.source})).skip(offset),
                    )?;
                    answer["section"] = json!("source");
                    answer["items"] = json!(items);
                    answer["nextOffset"] = json!(next);
                    return Ok(answer);
                }
                if section == "rows" || section == "views" {
                    if a.get("formulaName").is_some()
                        || (section != "views" && a.get("issuesOnly").is_some())
                    {
                        return Err("Formula options require section=formulas");
                    }
                    if section == "views" {
                        return v.mcp_views(doc, a, answer);
                    }
                    return v.mcp_rows(doc, a, answer);
                }
                if section != "formulas" {
                    return Err("Unknown base section");
                }
                return formula_catalog(
                    doc,
                    a,
                    json!({"path":v.path,"revision":revision,"token":token}),
                );
            }
            if ["filter", "formulaName", "snapshot", "issuesOnly"]
                .iter()
                .any(|key| a.get(*key).is_some())
            {
                return Err("Formula options require section=formulas");
            }
            if offset == 0 && a.get("itemOffset").is_none() {
                if let Ok(filters) = doc.filters() {
                    answer["filters"] = json!({"common":filters.common,"local":filters.local});
                }
                if let Ok(group) = doc.grouping() {
                    answer["grouping"] = json!({"property":group.property,"descending":group.descending,"order":group.order,"rowLimit":group.limit});
                }
                if let Ok((rules, names)) = doc.summary_options() {
                    answer["summary"] = json!({"rules":rules,"definitions":names});
                }
                if let Ok(style) = doc.appearance() {
                    answer["appearance"] = appearance_settings(style);
                }
                if let Ok(columns) = doc.columns() {
                    answer["columns"] = json!({"keys":columns.order,"titles":columns.titles});
                }
                if let Ok((sort, descending)) = doc.sorting() {
                    answer["savedSort"] = json!({"keys":sort.order,"descendingKeys":descending});
                }
            }
            match &doc.table {
                Err(error) => answer["error"] = json!(error),
                Ok(t) => {
                    let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                    let kind = match t.presentation {
                        Presentation::Table => "table",
                        Presentation::Cards { .. } => "cards",
                        Presentation::List { .. } => "list",
                    };
                    let records =
                        t.rows.iter().enumerate().skip(offset).take(limit).map(
                            |(index, row)| json!({"index":index,"path":row.path,"group":row.group,"groupState":v.group_state(t,index),"cells":row.cells,"displayOverrides":v.cell_overrides(t,row),"propertyPresent":(0..row.cells.len()).map(|i|row.property_present(i)).collect::<Vec<_>>(),"cellLinks":row.link_cells,"imageCells":row.image_cells,"iconCells":row.icon_cells,"groupIcons":row.group_icons,"htmlCells":row.html_cells,"groupHtml":row.group_html,"cover":cards::describe_cover(row)}),
                        );
                    let (rows, next) = mcp_session::record_page(a, offset, t.rows.len(), records)?;
                    let summaries = summary_page(t, offset, rows.len());
                    answer["table"] = json!({"presentation":kind,"cellFormats":(0..t.headers.len()).map(|i|v.column_format(t,i).id()).collect::<Vec<_>>(),"headers":t.headers,"propertyNames":(0..t.headers.len()).map(|i|t.property_name(i)).collect::<Vec<_>>(),"noteKeys":(0..t.headers.len()).map(|i|t.note_key(i)).collect::<Vec<_>>(),"widths":t.widths,"rows":rows,
                        "summaries":summaries,"groupLabel":t.group_label,"skipped":t.skipped,"incompleteYaml":t.incomplete_yaml,
                        "incompleteBacklinks":t.incomplete_backlinks,"total":t.rows.len()});
                    answer["nextOffset"] = json!(next);
                }
            }
            return Ok(answer);
        }
        if [
            "searchAction",
            "viewIndex",
            "page",
            "sortColumn",
            "restoreOrder",
            "copyViewUri",
            "copyViewLink",
            "copyBlock",
            "exportCsv",
            "csvFormatted",
            "csvSeparator",
            "resetDisplay",
            "copyTsv",
            "copyMarkdown",
            "sourceVisible",
            "refresh",
            "openCover",
            "openRow",
            "revealRow",
            "revealColumn",
            "measureColumn",
            "formatColumn",
            "foldGroup",
            "foldAll",
            "rangeAction",
            "linkAction",
            "x",
        ]
        .iter()
        .filter(|k| a.get(**k).is_some())
        .count()
            != 1
            || (a.get("resultByteOffset").is_some()
                && !matches!(
                    a["searchAction"].as_str(),
                    Some("readResultCell" | "readMatch" | "showResultCell")
                ))
            || (a.get("searchAction").is_none()
                && [
                    "filter",
                    "resultIndex",
                    "resultPath",
                    "resultColumn",
                    "resultName",
                    "occurrence",
                ]
                .iter()
                .any(|k| a.get(*k).is_some()))
            || a.get("formatColumn").is_some() != a.get("cellFormat").is_some()
            || a.get("x").is_some() != a.get("y").is_some()
            || a.get("coverPath").is_some() != a.get("openCover").is_some()
            || a.get("rowPath").is_some()
                != (a.get("openCover").is_some()
                    || a.get("linkAction").is_some()
                    || a.get("openRow").is_some()
                    || a.get("revealRow").is_some()
                    || a.get("foldGroup").is_some())
            || !super::selection::valid_range_fields(a, a.get("rangeAction").is_some())
            || !super::cell_links::valid_fields(a, a.get("linkAction").is_some())
            || (a.get("paneType").is_some()
                && a.get("openRow").is_none()
                && a["linkAction"] != "follow")
            || a.get("collapsed").is_some() != a.get("foldGroup").is_some()
            || cx.has_active_drag()
            || (a.get("descending").is_some() && a.get("sortColumn").is_none())
        {
            return Err("Choose one navigation action");
        }
        if v.row_writes.pending() && v.can_reload() && a.get("refresh").is_none() {
            return Err("Wait for pending Base rows and read desktop_base again");
        }
        if let Some(value) = a.get("openCover") {
            let index = value
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("Expected absolute row index")?;
            let weak = Arc::downgrade(&v.generation);
            self.open_card_cover(
                None,
                &weak,
                index,
                a["rowPath"].as_str().ok_or("Missing rowPath")?,
                a["coverPath"].as_str().ok_or("Missing coverPath")?,
                w,
                cx,
            )?;
            return Ok(json!({"dispatched":true,"path":a["coverPath"]}));
        }
        if a.get("searchAction").is_some() {
            return self.mcp_base_search(a, w, cx);
        }
        if a.get("refresh").is_some() {
            if a["refresh"] != true {
                return Err("Use refresh=true");
            }
            let generation = Arc::downgrade(&v.generation);
            self.refresh_base_view(&generation, cx)?;
            return Ok(json!({"dispatched":true,"checking":true}));
        }
        if !v.mcp_idle() || self.v.base_changed(&v.path, revision) {
            return Err("Base busy or changed on disk");
        }
        if a.get("rangeAction").is_some() {
            let weak = Arc::downgrade(&v.generation);
            return self.mcp_range(pending, None, &weak, a, w, cx);
        }
        if a.get("linkAction").is_some() {
            let weak = Arc::downgrade(&v.generation);
            return self.mcp_cell_links(None, &weak, a, w, cx);
        }
        if let Some(value) = a.get("foldAll") {
            v.set_fold(None, value.as_bool().ok_or("Expected boolean foldAll")?)?;
        } else if let Some(value) = a
            .get("openRow")
            .or_else(|| a.get("revealRow"))
            .or_else(|| a.get("foldGroup"))
        {
            let index = value.as_u64().ok_or("Expected absolute row index")? as usize;
            let table = doc.table.as_ref().map_err(|_| "No table")?;
            let row = table
                .rows
                .get(index)
                .filter(|r| a["rowPath"] == r.path)
                .ok_or("Check row index and exact rowPath")?;
            if a.get("foldGroup").is_some() {
                v.set_fold(
                    Some(index),
                    a["collapsed"]
                        .as_bool()
                        .ok_or("Expected boolean collapsed")?,
                )?;
            } else if a.get("openRow").is_some() {
                if v.source
                    || !(v.offset..v.offset + PAGE).contains(&index)
                    || v.folds.hidden(table, index)
                {
                    return Err("Reveal this row first");
                }
                let path = row.path.clone();
                if !self.v.contains_note(&path)
                    && !self.v.is_board(&path)
                    && !self.v.is_base(&path)
                    && self.v.local_media(&path) != Some(vault::LocalMedia::Pdf)
                {
                    return Err("Unsupported row target");
                }
                if !self.place_base_target(
                    None,
                    path,
                    String::new(),
                    super::cell_links::pane_type(a)?,
                    w,
                    cx,
                ) {
                    return Err("Row destination unavailable");
                }
            } else if !v.reveal_row(index, w, cx) {
                return Err("Row unavailable");
            }
        } else if let Some(index) = a.get("formatColumn") {
            let column = index.as_u64().ok_or("Expected column index")? as usize;
            return v.set_column_format(
                column,
                a["cellFormat"].as_str().ok_or("Specify cellFormat")?,
                cx,
            );
        } else if let Some(index) = a.get("measureColumn") {
            let column = index.as_u64().ok_or("Expected column index")? as usize;
            return Ok(
                json!({"column":column,"pixels":v.fit_pixels(column,w)?,"page":v.offset/PAGE}),
            );
        } else if let Some(index) = a.get("revealColumn") {
            v.reveal_column(index.as_u64().ok_or("Expected column index")? as usize)?;
        } else if a.get("x").is_some() {
            let scroll = v.displayed_scroll();
            let max = scroll.max_offset();
            let x = px(a["x"].as_u64().ok_or("Expected x in pixels")? as f32).min(max.x);
            let y = px(a["y"].as_u64().ok_or("Expected y in pixels")? as f32).min(max.y);
            scroll.set_offset(point(-x, -y));
        } else if a.get("copyViewUri").is_some() {
            if a["copyViewUri"] != true || v.checking {
                return Err("Use copyViewUri=true after refresh");
            }
            return copy_view_uri(&self.v, &v.path, doc, cx);
        } else if a.get("copyViewLink").is_some() {
            if a["copyViewLink"] != true || v.checking {
                return Err("Use copyViewLink=true after refresh");
            }
            return copy_view_link(&self.v, &v.path, doc, self.workspace.links.markdown, cx);
        } else if let Some(value) = a.get("resetDisplay") {
            if value != true {
                return Err("Use resetDisplay=true");
            }
            return v.reset_display(cx);
        } else if let Some(value) = a.get("csvFormatted") {
            return v
                .set_csv_formatted(value.as_bool().ok_or("Use csvFormatted=true or false")?, cx);
        } else if let Some(value) = a.get("csvSeparator") {
            let separator = match value.as_str() {
                Some("comma") => vault::bases::CsvSeparator::Comma,
                Some("semicolon") => vault::bases::CsvSeparator::Semicolon,
                _ => return Err("Choose comma or semicolon"),
            };
            return v.set_csv_separator(separator, cx);
        } else if a.get("exportCsv").is_some() {
            if a["exportCsv"] != true {
                return Err("Use exportCsv=true");
            }
            return v.start_csv(self.v.clone(), CsvScope::View, cx);
        } else if a.get("copyTsv").is_some() || a.get("copyMarkdown").is_some() {
            let markdown = a.get("copyMarkdown").is_some();
            if a[if markdown { "copyMarkdown" } else { "copyTsv" }] != true
                || v.checking
                || v.source
            {
                return Err("Use copyTsv=true or copyMarkdown=true in a refreshed table");
            }
            return copy_result(doc, markdown, cx);
        } else if a.get("copyBlock").is_some() {
            if a["copyBlock"] != true || v.checking {
                return Err("Use copyBlock=true after refresh");
            }
            let text = vault::base_markdown(&doc.source)
                .map_err(|_| "Review unsupported Base fields before copying as Markdown")?;
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            return Ok(json!({"copied":true}));
        } else if let Some(value) = a.get("sourceVisible") {
            v.selection = None;
            v.source = value.as_bool().ok_or("Expected boolean sourceVisible")?;
        } else if let Some(index) = a["viewIndex"].as_u64() {
            if index as usize >= doc.views.len() {
                return Err("Unknown view");
            }
            let path = v.path.clone();
            self.show_base(path, Some(index as usize), w, cx);
        } else if let Some(page) = a["page"].as_u64() {
            let total = doc.table.as_ref().map_err(|_| "No table")?.rows.len();
            let start = (page as usize)
                .checked_mul(PAGE)
                .filter(|i| *i < total)
                .ok_or("Invalid page")?;
            v.move_page(start);
        } else {
            let order = if a["restoreOrder"] == true {
                None
            } else {
                Some((
                    a["sortColumn"].as_u64().ok_or("Missing column")? as usize,
                    a["descending"] == true,
                ))
            };
            if !v.set_order(order) {
                return Err("Column unavailable");
            }
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}

use std::sync::Weak;
use vault::bases::RenamePlan;
impl View {
    pub(crate) fn mcp_token(&self, revision: &str) -> String {
        let mut hash = Sha256::new();
        hash.update(self.path.as_bytes());
        hash.update(revision.as_bytes());
        hash.update(self.folds.version.to_le_bytes());
        hash.update([
            self.csv_separator.symbol() as u8,
            u8::from(self.csv_formatted()),
        ]);
        if let Some(formats) = self.formats.get(&self.index) {
            for (key, format) in formats {
                hash.update(key.len().to_le_bytes());
                hash.update(key.as_bytes());
                hash.update(format.id().as_bytes());
            }
        }
        if let Some(sample) = self.random_sample() {
            hash.update(sample.as_bytes());
        }
        if let Some(stamp) = self.search_stamp() {
            hash.update(stamp.as_bytes());
        }
        hash.update(format!("{:?}/{:?}", self.link_page, self.range_state()));
        hash.update(format!(
            "{:p}/{}/{:?}/{}/{}",
            Arc::as_ptr(&self.generation),
            self.index,
            self.sort,
            self.source,
            self.offset
        ));
        hash.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    }
    pub(super) fn mcp_idle(&self) -> bool {
        self.external.is_none() && self.can_reload()
    }

    // Refresh is allowed to recover an externally changed Base, but must
    // never discard an open definition, summary or cell draft.
    pub(super) fn can_reload(&self) -> bool {
        self.paste.is_none()
            && self.summary.is_none()
            && !self.editing_cursor()
            && self.cell.is_none()
            && self.edit.is_none()
            && self.empty.is_none()
            && self.resize.is_none()
            && self.cell_load.is_none()
    }
}
impl Desk {
    pub(crate) fn mcp_base_context(
        &self,
        a: &Value,
    ) -> Result<(&Document, Weak<()>), &'static str> {
        let view = self
            .base
            .as_ref()
            .filter(|v| {
                self.workspace.bases
                    && v.path == a["path"]
                    && v.mcp_idle()
                    && !v.row_writes.pending()
            })
            .ok_or("Base unavailable or busy")?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base not ready")?;
        let revision = doc.file_revision().ok_or("Standalone base required")?;
        if a["token"] != view.mcp_token(revision) || self.v.base_changed(&view.path, revision) {
            return Err("Base changed. Request desktop_base again.");
        }
        Ok((doc, Arc::downgrade(&view.generation)))
    }

    pub(crate) fn mcp_plan_base(
        &self,
        a: &Value,
    ) -> Result<(RenamePlan, Weak<()>, Option<usize>), &'static str> {
        let (doc, generation) = self.mcp_base_context(a)?;
        let view = self.base.as_ref().ok_or("Base closed")?;
        let path = &view.path;
        let string = |key: &str| a[key].as_str().ok_or("Missing string parameter");
        let index = || {
            a["index"]
                .as_u64()
                .map(|n| n as usize)
                .ok_or("Missing index")
        };
        let operation = string("operation")?;
        let params = |keys: &[&str]| mcp_session::check_parameters(a, keys);
        let added = matches!(operation, "add" | "duplicate").then_some(doc.views.len());
        let plan = match operation {
            "rename" => {
                params(&["name"])?;
                self.v.plan_base_rename(path, doc, string("name")?)
            }
            "add" => {
                params(&["name", "kind"])?;
                self.v
                    .plan_base_add_view(path, doc, string("name")?, string("kind")?)
            }
            "duplicate" => {
                params(&["name"])?;
                self.v.plan_base_duplicate_view(path, doc, string("name")?)
            }
            "move" => {
                params(&["index"])?;
                self.v.plan_base_move_view(path, doc, view.index, index()?)
            }
            "remove" => {
                params(&[])?;
                self.v.plan_base_remove_view(path, doc)
            }
            "width" => {
                params(&["index", "pixels"])?;
                let width = a["pixels"].as_u64().ok_or("Missing pixels")? as u16;
                self.v
                    .plan_base_width(path, doc, index()?, (width != 0).then_some(width))
            }
            "moveColumn" => {
                params(&["property", "index"])?;
                let keys = moved_order(view, a)?;
                self.v.plan_base_columns(path, doc, &keys)
            }
            "columns" | "sort" => {
                let keys = serde_json::from_value::<Vec<String>>(a["keys"].clone())
                    .map_err(|_| "Missing keys")?;
                if operation == "columns" {
                    params(&["keys", "displayNamesJson"])?;
                    self.v
                        .plan_base_columns_and_titles(path, doc, &keys, &display_names(a)?)
                } else {
                    params(&["keys", "descendingKeys"])?;
                    let descending: std::collections::BTreeSet<String> = a
                        .get("descendingKeys")
                        .map(|v| serde_json::from_value(v.clone()))
                        .transpose()
                        .map_err(|_| "Invalid descendingKeys")?
                        .unwrap_or_default();
                    if !descending.iter().all(|key| keys.contains(key)) {
                        return Err("Descending keys must occur in keys");
                    }
                    self.v.plan_base_sort(path, doc, &keys, &descending)
                }
            }
            "filters" => {
                params(&["commonJson", "localJson"])?;
                let mut next = doc.filters().map_err(|_| "Cannot load filters")?;
                update_filters(&mut next, a)?;
                self.v.plan_base_filters(path, doc, &next)
            }
            "grouping" => {
                params(&[
                    "property",
                    "descending",
                    "orderJson",
                    "rowLimit",
                    "clearLimit",
                ])?;
                let mut next = doc.grouping().map_err(|_| "Cannot load grouping")?;
                update_grouping(&mut next, a, true)?;
                self.v.plan_base_grouping(path, doc, &next)
            }
            "appearance" => {
                let mut next = doc
                    .appearance()
                    .map_err(|_| "Cannot load view appearance")?;
                update_appearance(&mut next, a, params)?;
                self.v.plan_base_appearance(path, doc, &next)
            }
            "summary" => {
                params(&["property", "name", "expression", "create"])?;
                let mut rules = doc.summary_rules().map_err(|_| "Choose a table")?;
                let key = string("property")?;
                let name = string("name")?;
                if name.is_empty() {
                    rules.remove(key);
                } else {
                    rules.insert(key.into(), name.into());
                }
                let definition = match (a["expression"].as_str(), a["create"].as_bool()) {
                    (None, None) => None,
                    (Some(expr), Some(create)) if !name.is_empty() => Some((name, expr, create)),
                    _ => return Err("Custom summary requires name, expression and create"),
                };
                self.v.plan_base_summary_edit(path, doc, &rules, definition)
            }
            "renameFormula" => {
                params(&["name", "newName"])?;
                self.v
                    .plan_base_rename_formula(path, doc, string("name")?, string("newName")?)
            }
            "removeFormula" => {
                params(&["name"])?;
                self.v.plan_base_remove_formula(path, doc, string("name")?)
            }
            "formula" => {
                params(&["name", "expression", "create", "show"])?;
                self.v.plan_base_formula(
                    path,
                    doc,
                    string("name")?,
                    string("expression")?,
                    a["create"].as_bool().ok_or("Missing create")?,
                    a["show"].as_bool().ok_or("Missing show")?,
                )
            }
            _ => return Err("Unknown base operation"),
        }
        .map_err(|_| "Cannot prepare this change. Check view, values and YAML structure.")?;
        Ok((plan, generation, added))
    }

    pub(crate) fn mcp_commit_base(
        &mut self,
        path: &str,
        plan: &RenamePlan,
        generation: &Weak<()>,
        added: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.workspace.bases
            || !self.base.as_ref().is_some_and(|v| {
                v.path == path && v.mcp_idle() && generation.ptr_eq(&Arc::downgrade(&v.generation))
            })
        {
            return Err("Base changed or busy. Prepare again.");
        }
        self.v
            .apply_base_rename(plan, true)
            .map_err(|_| "Save unconfirmed. Re-read the base before retrying.")?;
        self.refresh_renamed_base(path, plan, added, cx);
        self.status = "База сохранена через MCP".into();
        Ok(())
    }
}

pub(super) fn copy_view_uri(vault: &Vault, path: &str, doc: &Document, cx: &mut App) -> Reply {
    let text = vault
        .base_view_uri(path, doc)
        .map_err(|_| "Refresh the file and choose a unique named base view")?;
    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    Ok(json!({"copied":true,"text":text,"baseView":doc.link_name()}))
}

pub(super) fn copy_view_link(
    vault: &Vault,
    path: &str,
    doc: &Document,
    markdown: bool,
    cx: &mut App,
) -> Reply {
    let text = vault
        .clipboard_base_view(path, doc, markdown)
        .map_err(|_| "Refresh the file and choose a unique, unambiguous named base view")?;
    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    Ok(json!({"copied":true,"text":text,"markdown":markdown,"baseView":doc.link_name()}))
}

pub(super) fn copy_result(doc: &Document, markdown: bool, cx: &mut App) -> Reply {
    let table = doc.table.as_ref().map_err(|_| "No table")?;
    let text = if markdown {
        table.clipboard_markdown()?
    } else {
        table.clipboard_tsv()?
    };
    let bytes = text.len();
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    Ok(
        json!({"copied":true,"rows":table.rows.len(),"columns":table.headers.len(),
        "headers":true,"bytes":bytes,"format":if markdown {"markdown"} else {"tsv"}}),
    )
}
