use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

impl Desk {
    pub(crate) fn mcp_base(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let navigate = name == "desktop_base_navigate";
        if !self.workspace.bases || (navigate && (self.mcp_dialog_open() || self.jump_busy(cx))) {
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
            let mut answer = json!({"path":v.path,"revision":revision,"token":token,"viewIndex":v.index,"views":doc.views,
                "page":v.offset/PAGE,"pageSize":PAGE,"sourceVisible":v.source,"externalChange":v.external.is_some(),
                "sort":v.sort.map(|(column,descending)|json!({"column":column,"descending":descending}))});
            if let Some(section) = a.get("section") {
                if section != "formulas" {
                    return Err("Unknown base section");
                }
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
                let snapshot =
                    mcp_session::digest_hex(&json!([token, query, focus, issues]).to_string());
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
                return Ok(
                    json!({"path":v.path,"revision":revision,"token":token,"section":"formulas","snapshot":snapshot,"total":total,"items":items,"nextOffset":next,"incomplete":catalog.incomplete}),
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
                    answer["appearance"] = match style.presentation {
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
                    };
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
                        t.rows.iter().skip(offset).take(limit).map(
                            |row| json!({"path":row.path,"group":row.group,"cells":row.cells}),
                        );
                    let (rows, next) = mcp_session::record_page(a, offset, t.rows.len(), records)?;
                    // A group can start on the preceding page. Empty tables can
                    // also carry a summary at zero.
                    let first = t
                        .summaries
                        .range(..=offset)
                        .next_back()
                        .map(|(i, _)| *i)
                        .unwrap_or(offset);
                    let summaries = t
                        .summaries
                        .range(first..offset + rows.len().max(1))
                        .collect::<std::collections::BTreeMap<_, _>>();
                    answer["table"] = json!({"presentation":kind,"headers":t.headers,"noteKeys":(0..t.headers.len()).map(|i|t.note_key(i)).collect::<Vec<_>>(),"widths":t.widths,"rows":rows,
                        "summaries":summaries,"groupLabel":t.group_label,"skipped":t.skipped,"incompleteYaml":t.incomplete_yaml,
                        "incompleteBacklinks":t.incomplete_backlinks,"total":t.rows.len()});
                    answer["nextOffset"] = json!(next);
                }
            }
            return Ok(answer);
        }
        if !v.mcp_idle() || self.v.base_changed(&v.path, revision) {
            return Err("Base busy or changed on disk");
        }
        if ["viewIndex", "page", "sortColumn", "restoreOrder"]
            .iter()
            .filter(|k| a.get(**k).is_some())
            .count()
            != 1
            || (a.get("descending").is_some() && a.get("sortColumn").is_none())
        {
            return Err("Choose one navigation action");
        }
        if let Some(index) = a["viewIndex"].as_u64() {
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
    pub(super) fn mcp_token(&self, revision: &str) -> String {
        let mut hash = Sha256::new();
        hash.update(self.path.as_bytes());
        hash.update(revision.as_bytes());
        hash.update(format!(
            "{:p}/{}/{:?}",
            Arc::as_ptr(&self.generation),
            self.index,
            self.sort
        ));
        hash.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    }
    pub(super) fn mcp_idle(&self) -> bool {
        self.external.is_none()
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
            .filter(|v| self.workspace.bases && v.path == a["path"] && v.mcp_idle())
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
            "columns" | "sort" => {
                let keys = serde_json::from_value::<Vec<String>>(a["keys"].clone())
                    .map_err(|_| "Missing keys")?;
                if operation == "columns" {
                    params(&["keys"])?;
                    self.v.plan_base_columns(path, doc, &keys)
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
                for (key, value) in [
                    ("commonJson", &mut next.common),
                    ("localJson", &mut next.local),
                ] {
                    if let Some(raw) = a[key].as_str() {
                        *value = serde_json::from_str(raw).map_err(|_| "Invalid filter JSON")?;
                    }
                }
                self.v.plan_base_filters(path, doc, &next)
            }
            "grouping" => {
                params(&["property", "descending", "orderJson", "rowLimit"])?;
                let mut next = doc.grouping().map_err(|_| "Cannot load grouping")?;
                if let Some(key) = a["property"].as_str() {
                    if next.property != key {
                        next.order = None;
                        next.descending = false;
                    }
                    next.property = key.into();
                }
                if let Some(desc) = a["descending"].as_bool() {
                    next.descending = desc;
                }
                if let Some(raw) = a["orderJson"].as_str() {
                    next.order =
                        serde_json::from_str(raw).map_err(|_| "Expected JSON array or null")?;
                }
                if let Some(n) = a["rowLimit"].as_u64() {
                    next.limit = (n != 0).then_some(n as usize);
                }
                self.v.plan_base_grouping(path, doc, &next)
            }
            "appearance" => {
                let mut next = doc
                    .appearance()
                    .map_err(|_| "Cannot load view appearance")?;
                match &mut next.presentation {
                    Presentation::Cards {
                        width,
                        aspect,
                        contain,
                    } => {
                        params(&["cardWidth", "aspectPercent", "contain", "image"])?;
                        if let Some(n) = a["cardWidth"].as_u64() {
                            *width = n as f32;
                        }
                        if let Some(n) = a["aspectPercent"].as_u64() {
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
