use super::super::Expr;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormulaInfo {
    pub expression: String,
    pub dependencies: BTreeSet<String>,
    pub dependents: BTreeSet<String>,
    pub missing: BTreeSet<String>,
    pub cycle: bool,
    pub common_filter: bool,
    pub display_settings: bool,
    pub views: BTreeMap<usize, BTreeSet<&'static str>>,
    pub error: Option<String>,
}

impl FormulaInfo {
    pub fn has_issue(&self) -> bool {
        self.cycle || self.error.is_some() || !self.missing.is_empty()
    }
}

pub struct FormulaCatalog {
    pub entries: BTreeMap<String, FormulaInfo>,
    pub incomplete: bool,
    view_count: usize,
    pub(in crate::bases) referenced_properties: BTreeSet<String>,
}

fn names(expression: Result<Expr>, properties: &mut BTreeSet<String>) -> Result<BTreeSet<String>> {
    fn record(properties: &mut BTreeSet<String>, name: &str) {
        if !name.is_empty() && !name.chars().any(char::is_control) {
            properties.insert(format!("note.{name}"));
        }
    }

    fn visit(expr: &Expr, result: &mut BTreeSet<String>, properties: &mut BTreeSet<String>) {
        match expr {
            Expr::Key(key) => {
                if let Some(name) = key.strip_prefix("formula.") {
                    result.insert(name.to_owned());
                } else {
                    let field = key.strip_prefix("this.").unwrap_or(key);
                    if !matches!(field, "file" | "note" | "this" | "value" | "index" | "acc")
                        && let Some(name) = crate::bases::property_name(field)
                    {
                        record(properties, name);
                    }
                }
            }
            Expr::Call(op, args) => {
                let selector = match (op.as_str(), args.as_slice()) {
                    ("file.hasProperty" | "this.file.hasProperty", [key])
                    | ("hasProperty", [_, key]) => Some(key),
                    ("field" | "index" | "contains", [owner, key])
                        if matches!(owner, Expr::Key(k) if matches!(k.as_str(), "file.properties" | "this.file.properties"))
                            || matches!(owner, Expr::Call(op, args) if matches!(op.as_str(), "field" | "index")
                                && matches!(args.as_slice(), [_, Expr::Const(Value::String(k))] if k == "properties")) =>
                    {
                        Some(key)
                    }
                    _ => None,
                };
                if let Some(key) = selector {
                    key.property_keys(&mut |name| record(properties, name));
                }
                for a in args {
                    visit(a, result, properties)
                }
            }
            _ => {}
        }
    }
    let mut result = BTreeSet::new();
    visit(&expression?, &mut result, properties);
    Ok(result)
}

impl Document {
    pub fn formula_catalog(&self) -> Result<FormulaCatalog> {
        FormulaCatalog::read(&parse(self.source.trim_start_matches('\u{feff}'))?)
    }
}

impl FormulaCatalog {
    // Two iterative passes over the dependency graph. A formula that merely
    // consumes a cycle is not itself a member of that cycle.
    fn cycles(&self) -> Vec<String> {
        let mut order = Vec::new();
        let mut seen = BTreeSet::new();
        for root in self.entries.keys() {
            if seen.contains(root) {
                continue;
            }
            let mut work = vec![(root, false)];
            while let Some((name, done)) = work.pop() {
                if done {
                    order.push(name);
                    continue;
                }
                let Some(info) = self.entries.get(name) else {
                    continue;
                };
                if !seen.insert(name) {
                    continue;
                }
                work.push((name, true));
                work.extend(info.dependencies.iter().map(|n| (n, false)));
            }
        }
        seen.clear();
        let mut result = Vec::new();
        for root in order.into_iter().rev() {
            if !seen.insert(root) {
                continue;
            }
            let mut component = vec![root];
            let mut at = 0;
            while at < component.len() {
                for name in &self.entries[component[at]].dependents {
                    if seen.insert(name) {
                        component.push(name);
                    }
                }
                at += 1;
            }
            if component.len() > 1 || self.entries[root].dependencies.contains(root) {
                result.extend(component.into_iter().cloned());
            }
        }
        result
    }
    pub(super) fn read(root: &Value) -> Result<Self> {
        let views = root["views"].as_array().ok_or("Нет представлений")?;
        let mut catalog = Self {
            entries: BTreeMap::new(),
            incomplete: false,
            view_count: views.len(),
            referenced_properties: BTreeSet::new(),
        };
        if let Some(definitions) = root.get("formulas") {
            let defs = definitions.as_object().ok_or("Неизвестный формат формул")?;
            for (name, value) in defs {
                let mut info = FormulaInfo {
                    expression: value.as_str().ok_or("Ожидалось выражение формулы")?.into(),
                    ..Default::default()
                };
                // A named formula may define a standalone regex, unlike a filter.
                match names(
                    crate::bases::expr::Parser::parse(&info.expression),
                    &mut catalog.referenced_properties,
                ) {
                    Ok(found) => {
                        info.missing = found
                            .iter()
                            .filter(|n| !defs.contains_key(n.as_str()))
                            .cloned()
                            .collect();
                        info.dependencies = found;
                    }
                    Err(error) => {
                        info.error = Some(error);
                        catalog.incomplete = true;
                    }
                }
                catalog.entries.insert(name.clone(), info);
            }
            for name in defs.keys() {
                for dep in catalog.entries[name].dependencies.clone() {
                    if let Some(target) = catalog.entries.get_mut(&dep) {
                        target.dependents.insert(name.clone());
                    }
                }
            }
        }
        if let Some(properties) = root["properties"].as_object() {
            for k in properties.keys() {
                if let Some(info) = k
                    .strip_prefix("formula.")
                    .and_then(|n| catalog.entries.get_mut(n))
                {
                    info.display_settings = true;
                }
            }
        }
        catalog.filter(&root["filters"], None);
        for (i, v) in views.iter().enumerate() {
            catalog.filter(&v["filters"], Some(i));
            let mut add = |key: &str, field: &'static str| {
                if let Some(info) = key
                    .strip_prefix("formula.")
                    .and_then(|n| catalog.entries.get_mut(n))
                {
                    info.views.entry(i).or_default().insert(field);
                }
            };
            for k in v["order"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                add(k, "order");
            }
            for item in v["sort"].as_array().into_iter().flatten() {
                if let Some(k) = item["property"].as_str() {
                    add(k, "sort");
                }
            }
            if let Some(k) = v["groupBy"]["property"].as_str() {
                add(k, "groupBy");
            }
            if let Some(k) = v["image"].as_str() {
                add(k, "image");
            }
            for field in ["columnSize", "column_size", "summaries"] {
                if let Some(map) = v[field].as_object() {
                    for k in map.keys() {
                        add(k, field);
                    }
                }
            }
        }
        for key in catalog.cycles() {
            if let Some(info) = catalog.entries.get_mut(&key) {
                info.cycle = true;
            }
        }
        Ok(catalog)
    }
    fn filter(&mut self, filter: &Value, view: Option<usize>) {
        let Ok(found) = names(Expr::filter(filter, 0), &mut self.referenced_properties) else {
            self.incomplete = true;
            return;
        };
        for name in found {
            if let Some(info) = self.entries.get_mut(&name) {
                if let Some(i) = view {
                    info.views.entry(i).or_default().insert("filters");
                } else {
                    info.common_filter = true;
                }
            }
        }
    }
    /// Traverse reverse edges once, including cycles. A shared filter affects
    /// every view. Unknown syntax must not hide a potentially affected view.
    pub fn affected(&self, name: &str) -> Vec<usize> {
        if self.incomplete {
            return (0..self.view_count).collect();
        }
        let mut pending = vec![name];
        let mut seen = BTreeSet::new();
        let mut views = BTreeSet::new();
        while let Some(k) = pending.pop() {
            if !seen.insert(k) {
                continue;
            }
            if let Some(info) = self.entries.get(k) {
                if info.common_filter {
                    return (0..self.view_count).collect();
                }
                views.extend(info.views.keys().copied());
                pending.extend(info.dependents.iter().map(String::as_str));
            }
        }
        views.into_iter().collect()
    }
    pub fn matching<'a>(
        &'a self,
        query: &str,
    ) -> impl Iterator<Item = (&'a String, &'a FormulaInfo)> {
        let q = query.trim().to_lowercase();
        self.entries.iter().filter(move |(name, info)| {
            q.is_empty()
                || format!("formula.{name}").to_lowercase().contains(&q)
                || info.expression.to_lowercase().contains(&q)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn references_propagate_to_filtered_views_without_matching_literals() {
        let catalog=FormulaCatalog::read(&json!({
            "formulas":{"Цена":"1","cost":"formula[\"Цена\"] * 2","total":"formula.cost + 1","literal":"\"formula.cost\""},
            "properties":{"formula.cost":{"displayName":"Сумма"}},
            "views":[{"order":["formula.total"]},{"filters":{"and":["formula.cost > 0"]}},{"order":["formula.literal"]},{"summaries":{"formula.cost":"Sum"}}]
        })).unwrap();
        assert!(!catalog.incomplete);
        assert!(catalog.entries["cost"].display_settings);
        assert_eq!(catalog.affected("Цена"), [0, 1, 3]);
        assert_eq!(catalog.affected("literal"), [2]);
        assert_eq!(catalog.matching("цЕНА").count(), 2);
        assert!(catalog.entries["literal"].dependencies.is_empty());
    }
    #[test]
    fn named_receivers_keep_url_file_and_list_methods_separate() {
        let catalog = FormulaCatalog::read(&json!({
            "formulas": {
                "Сайт": "link(\"https://example.org\", \"Docs\")",
                "Страница": "formula.Сайт",
                "Local file": "file(\"A.md\")",
                "refs": "formula[\"Local file\"].links",
                "columns": "formula[\"Local file\"].properties",
                "price": "note[\"Unit cost\"]"
            },
            "views": [{"order":["formula.Страница"]}]
        }))
        .unwrap();
        let columns = crate::bases::Columns {
            order: vec!["file.name".into(), "note.Unit cost".into()],
            titles: Default::default(),
            custom_titles: Default::default(),
        };
        for (prefix, yes, no) in [
            ("formula.Страница.", "lower()", "asFile()"),
            ("formula[\"Local file\"].", "hasLink()", "lower()"),
            ("formula.refs.map(value.", "asFile()", "round()"),
            ("formula.columns[\"Unit", "\"Unit cost\"]", "lower()"),
        ] {
            let items = catalog
                .suggestions(&columns, prefix, prefix.len(), None)
                .unwrap();
            assert!(
                items.iter().any(|s| s.insert == yes),
                "{prefix} needs {yes}"
            );
            assert!(
                items.iter().all(|s| s.insert != no),
                "{prefix} excludes {no}"
            );
        }
    }

    #[test]
    fn named_pattern_completion_respects_dependencies() {
        let catalog = FormulaCatalog::read(&json!({
            "views": [{"type":"table"}],
            "formulas": {"my digits": "/(?<num>[0-9]+)/g", "alias": "formula[\"my digits\"]"}
        }))
        .unwrap();
        let columns = crate::bases::Columns {
            order: vec![],
            titles: Default::default(),
            custom_titles: Default::default(),
        };
        for owner in ["formula.alias", r#"formula["my digits"]"#] {
            let source = format!("file.name.replace({owner}, '$<n");
            let choices = catalog
                .suggestions(&columns, &source, source.len(), None)
                .unwrap();
            assert!(choices.iter().any(|s| s.insert == "$<num>"));
            assert!(
                catalog
                    .suggestions(&columns, &source, source.len(), Some("my digits"))
                    .unwrap()
                    .is_empty()
            );
        }
    }

    #[test]
    fn property_suggestions_include_static_references_outside_columns() {
        let catalog = FormulaCatalog::read(&json!({
            "formulas": {"calc": "note.amount * this.note.rate", "text": "\"note.hidden\""},
            "filters": {"and": ["file.hasProperty(\"tax\")", "file.properties[\"Unit cost\"] > 0"]},
            "views": [{"filters": "note.status == \"done\""}]
        }))
        .unwrap();
        let columns = crate::bases::Columns {
            order: vec![],
            titles: Default::default(),
            custom_titles: Default::default(),
        };
        let choices = catalog.suggestions(&columns, "note.", 5, None).unwrap();
        let names: Vec<_> = choices.iter().map(|s| s.insert.as_str()).collect();
        assert_eq!(
            names,
            ["[\"Unit cost\"]", "amount", "rate", "status", "tax"]
        );
    }

    #[test]
    fn suggestions_skip_reverse_dependencies_even_for_new_names() {
        let catalog = FormulaCatalog::read(&json!({
            "formulas": {"tax": "formula.price", "total": "formula.tax + 1", "other": "1"},
            "views": [{}]
        }))
        .unwrap();
        let columns = crate::bases::Columns {
            order: vec![],
            titles: ["price", "tax", "total", "other", "absent"]
                .into_iter()
                .map(|name| (format!("formula.{name}"), String::new()))
                .collect(),
            custom_titles: Default::default(),
        };
        for name in ["price", "tax"] {
            let choices = catalog
                .suggestions(&columns, "formula.", 8, Some(name))
                .unwrap();
            assert_eq!(choices.len(), 1);
            assert_eq!(choices[0].insert, "other");
        }
    }

    #[test]
    fn cycle_members_exclude_consumers_and_unknown_references() {
        let mut data = json!({"formulas":{"a":"formula.b","b":"formula.a","self_ref":"formula.self_ref","consumer":"formula.a + formula.unknown","first":"1","other":"formula.first"},
            "filters":"formula.other > 0","views":[{},{"order":["formula.consumer"]}]});
        let catalog = FormulaCatalog::read(&data).unwrap();
        for name in ["a", "b", "self_ref"] {
            assert!(catalog.entries[name].cycle);
        }
        assert!(!catalog.entries["consumer"].cycle);
        assert!(catalog.entries["consumer"].missing.contains("unknown"));
        assert_eq!(catalog.affected("a"), [1]);
        assert_eq!(catalog.affected("first"), [0, 1]);
        data["formulas"]["other"] = json!("unsupported(1)");
        let catalog = FormulaCatalog::read(&data).unwrap();
        assert!(catalog.incomplete && catalog.entries["other"].error.is_some());
        assert_eq!(catalog.affected("a"), [0, 1]);
    }
}
