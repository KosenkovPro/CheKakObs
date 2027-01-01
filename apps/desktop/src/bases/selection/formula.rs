type DefinitionReview = (
    String,
    Option<rename::appearance::Sample>,
    Option<vault::bases::RestoreLinks>,
);

use super::*;
use vault::bases::{FormulaChange, ViewChange};

pub(crate) struct DefinitionPlan {
    pub(super) patch: Arc<vault::bases::EmbeddedEdit>,
    index: usize,
    shared_summary: Option<String>,
    formula_row: Option<String>,
    pub(super) owner: embedded::RangeOwner,
    pub(super) key: String,
    pub(super) generation: std::sync::Weak<()>,
    pub(super) at: (Host, usize),
    token: String,
}

impl DefinitionPlan {
    pub(crate) fn definition_job(
        &self,
    ) -> impl FnOnce(&Vault, &dyn Fn() -> bool) -> vault::Result<String> + Send + use<> {
        let job = self.inspected_job();
        move |vault, cancelled| job(vault, cancelled).map(|(report, _, _)| report)
    }

    pub(crate) fn inspected_job(
        &self,
    ) -> impl FnOnce(&Vault, &dyn Fn() -> bool) -> vault::Result<DefinitionReview> + Send + use<>
    {
        let patch = self.patch.clone();
        let index = self.index;
        let shared = self.shared_summary.clone();
        let row = self.formula_row.clone();
        let key = self.key.clone();
        move |vault, cancelled| {
            let mut sample = None;
            let report = patch.preview_definition(
                vault,
                index,
                shared.as_deref(),
                row.as_deref(),
                &key,
                |table| sample = rename::appearance::Sample::new(table),
                cancelled,
            )?;
            let links = patch
                .link_check()
                .map(|check| check.scan(vault, cancelled))
                .transpose()?;
            Ok((report, sample, links))
        }
    }
}

impl Desk {
    pub(super) fn definition_target(
        &self,
        at: Location,
        cx: &App,
    ) -> vault::Result<(&View, embedded::RangeOwner, String)> {
        let (view, owner) = self.range_view(at, cx)?;
        if !self.workspace.bases
            || self.review.is_some()
            || self.deleting.is_some()
            || self.move_progress.is_some()
            || self.rename.is_some()
            || cx.has_active_drag()
            || view.source
            || !view.mcp_idle()
            || view.checking
        {
            return Err("Завершите текущую операцию и обновите блок".into());
        }
        let owner = owner.ok_or("Выберите встроенную базу")?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        Ok((
            view,
            owner,
            view.mcp_token(doc.file_revision().unwrap_or_default()),
        ))
    }

    pub(super) fn plan_cursor_formula(
        &self,
        at: Location,
        expression: &str,
        cx: &App,
    ) -> vault::Result<DefinitionPlan> {
        let (view, _, _) = self.definition_target(at, cx)?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let (row, col) = view.selection.as_ref().ok_or("Выберите ячейку")?.cursor;
        let table = doc.table.as_ref().map_err(Clone::clone)?;
        let key = table.column_key(col).ok_or("Нет столбца")?;
        let path = table.rows.get(row).ok_or("Нет строки")?.path.clone();
        let name = key.strip_prefix("formula.").ok_or("Выберите формулу")?;
        let mut plan = self.plan_named_formula(at, name, FormulaChange::Edit(expression), cx)?;
        plan.formula_row = Some(path);
        Ok(plan)
    }

    pub(super) fn plan_named_formula(
        &self,
        at: Location,
        name: &str,
        change: FormulaChange<'_>,
        cx: &App,
    ) -> vault::Result<DefinitionPlan> {
        let (view, owner, token) = self.definition_target(at, cx)?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let patch = self.v.plan_embedded_formula(
            &view.path,
            doc,
            view.index,
            name,
            change,
            &owner.route,
        )?;
        let target = match change {
            FormulaChange::Rename(new) => new,
            _ => name,
        };
        Ok(DefinitionPlan {
            patch: Arc::new(patch),
            index: view.index,
            shared_summary: None,
            formula_row: None,
            key: format!("formula.{target}"),
            owner,
            generation: Arc::downgrade(&view.generation),
            at: at.ok_or("Нет блока")?,
            token,
        })
    }

    pub(super) fn plan_view_change(
        &self,
        at: Location,
        change: ViewChange<'_>,
        cx: &App,
    ) -> vault::Result<DefinitionPlan> {
        let (view, owner, token) = self.definition_target(at, cx)?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let (patch, index) =
            self.v
                .plan_embedded_view(&view.path, doc, view.index, change, &owner.route)?;
        Ok(DefinitionPlan {
            patch: Arc::new(patch),
            index,
            shared_summary: None,
            formula_row: None,
            key: "views".into(),
            owner,
            generation: Arc::downgrade(&view.generation),
            at: at.ok_or("Нет блока")?,
            token,
        })
    }

    pub(super) fn plan_view_width(
        &self,
        at: Location,
        key: &str,
        pixels: Option<u16>,
        cx: &App,
    ) -> vault::Result<DefinitionPlan> {
        let (view, owner, token) = self.definition_target(at, cx)?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let table = doc.table.as_ref().map_err(Clone::clone)?;
        let mut columns = (0..table.headers.len()).filter(|&i| table.column_key(i) == Some(key));
        let column = columns.next().ok_or("Нет столбца")?;
        if columns.next().is_some() {
            return Err("Ключ столбца повторяется".into());
        }
        let patch = self.v.plan_embedded_width(
            &view.path,
            doc,
            view.index,
            column,
            pixels,
            &owner.route,
        )?;
        Ok(DefinitionPlan {
            patch: Arc::new(patch),
            index: view.index,
            shared_summary: None,
            formula_row: None,
            key: key.into(),
            owner,
            generation: Arc::downgrade(&view.generation),
            at: at.ok_or("Нет блока")?,
            token,
        })
    }

    pub(super) fn plan_view_appearance(
        &self,
        at: Location,
        next: &vault::bases::Appearance,
        cx: &App,
    ) -> vault::Result<DefinitionPlan> {
        let (view, owner, token) = self.definition_target(at, cx)?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let patch =
            self.v
                .plan_embedded_appearance(&view.path, doc, view.index, next, &owner.route)?;
        Ok(DefinitionPlan {
            patch: Arc::new(patch),
            index: view.index,
            shared_summary: None,
            formula_row: None,
            key: "appearance".into(),
            owner,
            generation: Arc::downgrade(&view.generation),
            at: at.ok_or("Нет блока")?,
            token,
        })
    }

    pub(super) fn plan_view_filters(
        &self,
        at: Location,
        next: &vault::bases::Filters,
        cx: &App,
    ) -> vault::Result<DefinitionPlan> {
        let (view, owner, token) = self.definition_target(at, cx)?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let patch =
            self.v
                .plan_embedded_filters(&view.path, doc, view.index, next, &owner.route)?;
        Ok(DefinitionPlan {
            patch: Arc::new(patch),
            index: view.index,
            shared_summary: None,
            formula_row: None,
            key: "filters".into(),
            owner,
            generation: Arc::downgrade(&view.generation),
            at: at.ok_or("Нет блока")?,
            token,
        })
    }

    pub(super) fn plan_view_grouping(
        &self,
        at: Location,
        next: &vault::bases::Grouping,
        cx: &App,
    ) -> vault::Result<DefinitionPlan> {
        let (view, owner, token) = self.definition_target(at, cx)?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let patch =
            self.v
                .plan_embedded_grouping(&view.path, doc, view.index, next, &owner.route)?;
        Ok(DefinitionPlan {
            patch: Arc::new(patch),
            index: view.index,
            shared_summary: None,
            formula_row: None,
            key: "groupBy".into(),
            owner,
            generation: Arc::downgrade(&view.generation),
            at: at.ok_or("Нет блока")?,
            token,
        })
    }

    pub(super) fn plan_view_columns(
        &self,
        at: Location,
        keys: &[String],
        descending: Option<&std::collections::BTreeSet<String>>,
        titles: &std::collections::BTreeMap<String, String>,
        cx: &App,
    ) -> vault::Result<DefinitionPlan> {
        let (view, owner, token) = self.definition_target(at, cx)?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let patch = self.v.plan_embedded_columns(
            &view.path,
            doc,
            view.index,
            keys,
            descending,
            titles,
            &owner.route,
        )?;
        Ok(DefinitionPlan {
            patch: Arc::new(patch),
            index: view.index,
            shared_summary: None,
            formula_row: None,
            key: if descending.is_some() {
                "sort"
            } else {
                "order"
            }
            .into(),
            owner,
            generation: Arc::downgrade(&view.generation),
            at: at.ok_or("Нет блока")?,
            token,
        })
    }

    pub(super) fn plan_summary_name(
        &self,
        at: Location,
        name: &str,
        new: Option<&str>,
        cx: &App,
    ) -> vault::Result<DefinitionPlan> {
        let (view, owner, token) = self.definition_target(at, cx)?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let patch = self.v.plan_embedded_summary_name(
            &view.path,
            doc,
            view.index,
            name,
            new,
            &owner.route,
        )?;
        Ok(DefinitionPlan {
            patch: Arc::new(patch),
            index: view.index,
            shared_summary: new.map(str::to_owned),
            formula_row: None,
            owner,
            key: name.to_owned(),
            generation: Arc::downgrade(&view.generation),
            at: at.ok_or("Нет блока")?,
            token,
        })
    }

    pub(super) fn plan_column_summary(
        &self,
        at: Location,
        key: &str,
        name: &str,
        definition: Option<(&str, bool)>,
        cx: &App,
    ) -> vault::Result<DefinitionPlan> {
        let (view, owner, token) = self.definition_target(at, cx)?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let patch = self.v.plan_embedded_summary(
            &view.path,
            doc,
            view.index,
            key,
            name,
            definition,
            &owner.route,
        )?;
        Ok(DefinitionPlan {
            patch: Arc::new(patch),
            index: view.index,
            shared_summary: definition.map(|_| name.to_owned()),
            formula_row: None,
            owner,
            key: key.to_owned(),
            generation: Arc::downgrade(&view.generation),
            at: at.ok_or("Нет блока")?,
            token,
        })
    }

    pub(crate) fn mcp_embedded_edit(
        &self,
        a: &Value,
        cx: &App,
    ) -> Result<(DefinitionPlan, Value), &'static str> {
        let at = self.mcp_range_location(a, cx)?;
        if at.is_none() || a.get("tsv").is_some() {
            return Err("Use embedRow without tsv");
        }
        let value = || a["value"].as_str().ok_or("Supply value");
        if (a.get("groupFrom").is_some() || a.get("groupTo").is_some())
            && a["mode"] != "setGrouping"
        {
            return Err("Moving a group requires setGrouping");
        }
        if a.get("displayNamesJson").is_some() && a["mode"] != "setColumns" {
            return Err("displayNamesJson requires setColumns");
        }
        let plan = if matches!(
            a["mode"].as_str(),
            Some("addView" | "duplicateView" | "renameView" | "moveView" | "removeView")
        ) {
            let mode = a["mode"].as_str().ok_or("Missing mode")?;
            if a.as_object().is_none_or(|obj| {
                obj.keys().any(|k| match k.as_str() {
                    "mode" | "path" | "token" | "embedRow" | "ownerRevision" => false,
                    "kind" => mode != "addView",
                    "index" => mode != "moveView",
                    "value" => !matches!(mode, "addView" | "duplicateView" | "renameView"),
                    _ => true,
                })
            }) {
                return Err("Unexpected options for view change");
            }
            let change = match mode {
                "addView" => ViewChange::Add {
                    name: value()?,
                    kind: Some(a["kind"].as_str().ok_or("Specify kind")?),
                },
                "duplicateView" => ViewChange::Add {
                    name: value()?,
                    kind: None,
                },
                "renameView" => ViewChange::Rename(value()?),
                "moveView" => ViewChange::Move(
                    a["index"]
                        .as_u64()
                        .and_then(|i| usize::try_from(i).ok())
                        .ok_or("Specify zero-based destination index")?,
                ),
                "removeView" => ViewChange::Remove,
                _ => return Err("Unknown view operation"),
            };
            self.plan_view_change(at, change, cx).map_err(
                |_| "Check saved view, unique name, destination, supported YAML and view count",
            )?
        } else if a["mode"] == "moveColumn" {
            if a.as_object().is_none_or(|obj| {
                obj.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "mode"
                            | "path"
                            | "token"
                            | "embedRow"
                            | "ownerRevision"
                            | "property"
                            | "index"
                    )
                })
            }) {
                return Err("Use only property and index with moveColumn");
            }
            let (view, _, _) = self
                .definition_target(at, cx)
                .map_err(|_| "Refresh the block")?;
            let keys = crate::bases::mcp::moved_order(view, a)?;
            self.plan_view_columns(at, &keys, None, &Default::default(), cx)
                .map_err(|_| "Check saved view and column order")?
        } else if a.get("kind").is_some() || a.get("index").is_some() {
            return Err("kind requires addView and index requires moveView or moveColumn");
        } else if a["mode"] == "setWidth" {
            if a.as_object().is_none_or(|obj| {
                obj.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "mode"
                            | "path"
                            | "token"
                            | "embedRow"
                            | "ownerRevision"
                            | "property"
                            | "pixels"
                    )
                })
            }) {
                return Err("Use only property and pixels with setWidth");
            }
            let key = a["property"]
                .as_str()
                .ok_or("Supply exact property from columnKeys")?;
            let n = a["pixels"]
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .filter(|n| *n == 0 || (48..=4096).contains(n))
                .ok_or("Use 48 to 4096 pixels or 0 to reset")?;
            self.plan_view_width(at, key, (n != 0).then_some(n), cx)
                .map_err(|_| "Check saved table, unique column key and changed width")?
        } else if a.get("pixels").is_some() {
            return Err("pixels requires setWidth");
        } else if a["mode"] == "setAppearance" {
            let (view, _, _) = self
                .definition_target(at, cx)
                .map_err(|_| "Refresh the block")?;
            let mut next = view
                .data
                .as_ref()
                .and_then(|d| d.as_ref().ok())
                .ok_or("Refresh the view")?
                .appearance_at(view.index)
                .map_err(|_| "Cannot read saved appearance")?;
            crate::bases::mcp::update_appearance(&mut next, a, |allowed| {
                if a.as_object().is_some_and(|obj| {
                    obj.keys().all(|k| {
                        matches!(
                            k.as_str(),
                            "mode" | "path" | "token" | "embedRow" | "ownerRevision"
                        ) || allowed.contains(&k.as_str())
                    })
                }) {
                    Ok(())
                } else {
                    Err("Unexpected appearance options")
                }
            })?;
            self.plan_view_appearance(at, &next, cx)
                .map_err(|_| "Check saved appearance, dimensions and image property")?
        } else if [
            "cardWidth",
            "aspectPercent",
            "contain",
            "image",
            "marker",
            "indent",
            "separator",
        ]
        .iter()
        .any(|k| a.get(*k).is_some())
        {
            return Err("Appearance options require setAppearance");
        } else if a["mode"] == "setFilters" {
            if a.as_object().is_none_or(|obj| {
                obj.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "mode"
                            | "path"
                            | "token"
                            | "embedRow"
                            | "ownerRevision"
                            | "commonJson"
                            | "localJson"
                    )
                })
            }) {
                return Err("Unexpected filter options");
            }
            let (view, _, _) = self
                .definition_target(at, cx)
                .map_err(|_| "Refresh the block")?;
            let mut next = view
                .data
                .as_ref()
                .and_then(|d| d.as_ref().ok())
                .ok_or("Refresh the table")?
                .filters_at(view.index)
                .map_err(|_| "Cannot read saved filters")?;
            crate::bases::mcp::update_filters(&mut next, a)?;
            self.plan_view_filters(at, &next, cx)
                .map_err(|_| "Check saved filters, expressions and YAML")?
        } else if a.get("commonJson").is_some() || a.get("localJson").is_some() {
            return Err("Filter options require setFilters");
        } else if a["mode"] == "setGrouping" {
            if ["keys", "descendingKeys", "value", "expression", "create"]
                .iter()
                .any(|k| a.get(*k).is_some())
            {
                return Err("Unexpected grouping options");
            }
            let (view, _, _) = self
                .definition_target(at, cx)
                .map_err(|_| "Refresh the block")?;
            let doc = view
                .data
                .as_ref()
                .and_then(|d| d.as_ref().ok())
                .ok_or("Refresh the table")?;
            let mut next = doc
                .grouping_at(view.index)
                .map_err(|_| "Cannot read saved grouping")?;
            crate::bases::mcp::update_grouping(&mut next, doc.group_choices(), a, false)?;
            self.plan_view_grouping(at, &next, cx)
                .map_err(|_| "Check saved grouping, property, unique scalar values and row limit")?
        } else if ["descending", "orderJson", "rowLimit", "clearLimit"]
            .iter()
            .any(|k| a.get(*k).is_some())
        {
            return Err("Grouping options require setGrouping");
        } else if matches!(a["mode"].as_str(), Some("setColumns" | "setSort")) {
            if ["property", "value", "expression", "create"]
                .iter()
                .any(|k| a.get(*k).is_some())
            {
                return Err("Supply only keys and optional descendingKeys for sorting");
            }
            let keys: Vec<String> =
                serde_json::from_value(a["keys"].clone()).map_err(|_| "Supply ordered keys")?;
            let dirs = if a["mode"] == "setSort" {
                let list: Vec<String> = a
                    .get("descendingKeys")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(|_| "Invalid descendingKeys")?
                    .unwrap_or_default();
                let set: std::collections::BTreeSet<_> = list.iter().cloned().collect();
                if set.len() != list.len() || !set.iter().all(|k| keys.contains(k)) {
                    return Err("Use unique descendingKeys from keys");
                }
                Some(set)
            } else {
                if a.get("descendingKeys").is_some() {
                    return Err("descendingKeys requires setSort");
                }
                None
            };
            self.plan_view_columns(at,&keys,dirs.as_ref(),&crate::bases::mcp::display_names(a)?,cx).map_err(|_|"Check saved view, unique property keys, limits and summaries on hidden columns")?
        } else if a.get("keys").is_some() || a.get("descendingKeys").is_some() {
            return Err("keys require setColumns or setSort");
        } else if matches!(a["mode"].as_str(), Some("renameSummary" | "removeSummary")) {
            let rename = a["mode"] == "renameSummary";
            if a.as_object().is_none_or(|obj| {
                obj.keys().any(|k| {
                    !(matches!(
                        k.as_str(),
                        "mode" | "path" | "token" | "embedRow" | "ownerRevision" | "property"
                    ) || rename && k == "value")
                })
            }) {
                return Err("Supply only property and, for renameSummary, value");
            }
            let name = a["property"]
                .as_str()
                .ok_or("Supply exact name from summaryDefinitions in property")?;
            self.plan_summary_name(at, name, if rename { Some(value()?) } else { None }, cx)
                .map_err(|_| "Check saved block, summary name, uses and YAML structure")?
        } else if a["mode"] == "setSummary" {
            let value = value()?;
            let definition = match (a.get("expression"), a.get("create")) {
                (None, None) => None,
                (Some(Value::String(expr)), Some(Value::Bool(create))) if !value.is_empty() => {
                    Some((expr.as_str(), *create))
                }
                _ => {
                    return Err(
                        "Use a nonempty summary name in value with both expression and create",
                    );
                }
            };
            self.plan_column_summary(
                at,
                a["property"]
                    .as_str()
                    .ok_or("Supply property from columnKeys")?,
                value,
                definition,
                cx,
            )
            .map_err(|_| "Check saved block, column key and summary function")?
        } else {
            if a.get("expression").is_some() || a.get("create").is_some() {
                return Err("expression and create require setSummary");
            }
            if a["mode"] == "editFormula" && a.get("property").is_none() {
                self.plan_cursor_formula(at, value()?, cx)
                    .map_err(|_| "Check saved block and formula cell")?
            } else {
                let name = a["property"]
                    .as_str()
                    .and_then(|key| key.strip_prefix("formula."))
                    .filter(|s| !s.is_empty())
                    .ok_or("Supply property as formula.<name>")?;
                let change = match a["mode"].as_str() {
                    Some("createFormula") => FormulaChange::Create(value()?),
                    Some("editFormula") => FormulaChange::Edit(value()?),
                    Some("renameFormula") => FormulaChange::Rename(value()?),
                    Some("removeFormula") if a.get("value").is_none() => FormulaChange::Remove,
                    _ => return Err("Use a formula operation and omit value for removeFormula"),
                };
                self.plan_named_formula(at, name, change, cx).map_err(
                    |_| "Check formula name, expression, dependencies and saved definition",
                )?
            }
        };
        let patch = &plan.patch;
        let review = patch.review();
        let mut data = json!({"mode":a["mode"],"note":plan.owner.path,"ownerRevision":plan.owner.revision,
            "embedRow":plan.at.1,"route":plan.owner.route.iter().map(|(p,r)|json!({"path":p,"revision":r})).collect::<Vec<_>>(),
            "path":patch.path(),"revision":patch.revision(),"key":plan.key,"viewIndex":plan.index,"formulaRow":plan.formula_row,
            "before":review.before(),"after":review.after(),"extraFields":review.fields(),"preview":review.preview()});
        if let Some(removed) = review.removed_view() {
            data["removedView"] = json!(removed);
        }
        Ok((plan, data))
    }

    pub(crate) fn apply_embedded_edit(
        &mut self,
        plan: &DefinitionPlan,
        cx: &mut Context<Self>,
    ) -> vault::Result<String> {
        let (view, owner, token) = self.definition_target(Some(plan.at), cx)?;
        if owner != plan.owner
            || token != plan.token
            || !plan.generation.ptr_eq(&Arc::downgrade(&view.generation))
        {
            return Err("Изменился блок или выбранное представление".into());
        }
        let index = plan.index;
        let target = plan.patch.path().to_owned();
        plan.patch.apply(&self.v, true)?;
        for tab in self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .filter(|t| t.n.path == target)
        {
            self.sweep.pending.insert(tab.e.entity_id());
        }
        self.reload_edited_embed(
            plan.at,
            &plan.generation,
            index,
            plan.patch.review().preview(),
            cx,
        );
        self.refresh(cx);
        cx.notify();
        Ok(target)
    }
}
