use super::super::{Expr, Plan, expr::Parser};
use super::*;
use crate::properties::LocatedNode;
use serde_saphyr::Spanned;
use std::{collections::BTreeMap, ops::Range};

type Node = LocatedNode<Spanned<String>>;
const UNSAFE: &str = "Нельзя однозначно заменить имя с сохранением разметки YAML";

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Root,
    Definitions,
    Filters,
    Views,
    View,
    PropertyMap,
    Property,
    Group,
    Expression,
    Other,
}

struct Change<'a> {
    source: &'a str,
    old: &'a str,
    new: &'a str,
    from: String,
    to: String,
    patches: Vec<(Range<usize>, String)>,
    views: Vec<usize>,
    shared: bool,
    dependents: Vec<String>,
    inserted: usize,
    expressions: usize,
}

impl Change<'_> {
    // YAML folds and de-indents scalars. Only edit the physical expression
    // when it has exactly the same tokens as the decoded expression. The
    // complete YAML tree is compared with the intended change after patching.
    fn multiline(&self, token: &str, old: &str, new: &str) -> Result<String> {
        let start = if token.starts_with(['|', '>']) {
            token.find('\n').ok_or(UNSAFE)? + 1
        } else {
            0
        };
        let body = &token[start..];
        if Parser::tokens(body)? != Parser::tokens(old)? {
            return Err(UNSAFE.into());
        }
        let changed = Parser::rename_formula(body, self.old, self.new)?.ok_or(UNSAFE)?;
        if Parser::tokens(&changed)? != Parser::tokens(new)? {
            return Err(UNSAFE.into());
        }
        Ok(format!("{}{changed}", &token[..start]))
    }

    fn patch<T>(
        &mut self,
        location: &Spanned<T>,
        old: &str,
        new: &str,
        expression: bool,
    ) -> Result<()> {
        let span = location.defined.span();
        let start = span.byte_offset().ok_or(UNSAFE)? as usize;
        let end = start
            .checked_add(span.byte_len().ok_or(UNSAFE)? as usize)
            .ok_or(UNSAFE)?;
        let token = self.source.get(start..end).ok_or(UNSAFE)?;
        // The YAML scanner can start a block span at the first content
        // character, even for one line at EOF without a terminal newline.
        let own_line = expression
            && self.source[..start]
                .rsplit_once('\n')
                .is_some_and(|(_, indent)| indent.trim().is_empty());
        let replacement = if token.starts_with(['!', '&', '*']) {
            return Err(UNSAFE.into());
        } else if token.contains(['\n', '\r'])
            || token.starts_with(['|', '>'])
            || (own_line && token == old)
        {
            if !expression {
                return Err(UNSAFE.into());
            }
            self.multiline(token, old, new)?
        } else if parse::<Value>(token)? != old {
            return Err(UNSAFE.into());
        } else if token.starts_with('\'') {
            format!("'{}'", new.replace('\'', "''"))
        } else {
            serde_json::to_string(new).map_err(err)?
        };
        self.inserted += replacement.len();
        if self.inserted > 1_048_576 {
            return Err("Превышен лимит 1 МиБ".into());
        }
        self.patches.push((start..end, replacement));
        Ok(())
    }

    fn key(&self, key: &str) -> Result<Option<String>> {
        if key == self.to {
            return Err(format!("Ссылка {} уже существует", self.to));
        }
        Ok((key == self.from).then(|| self.to.clone()))
    }

    fn walk(&mut self, node: &Spanned<Node>, value: &mut Value, scope: Scope) -> Result<()> {
        use Scope::*;
        match &node.value {
            Node::Scalar(Value::String(s)) => {
                let next = match scope {
                    Expression | Filters => Parser::rename_formula(s, self.old, self.new)?,
                    Property => self.key(s)?,
                    _ => None,
                };
                if let Some(next) = next {
                    let expression = matches!(scope, Expression | Filters);
                    if expression {
                        self.expressions += 1;
                    }
                    self.patch(node, s, &next, expression)?;
                    *value = Value::String(next);
                }
            }
            Node::Scalar(_) => {}
            Node::List(items) => {
                let values = value.as_array_mut().ok_or(UNSAFE)?;
                if values.len() != items.len() {
                    return Err(UNSAFE.into());
                }
                for (i, (child, v)) in items.iter().zip(values).enumerate() {
                    let before = self.patches.len();
                    self.walk(child, v, if scope == Views { View } else { scope })?;
                    if scope == Views && self.patches.len() != before {
                        self.views.push(i);
                    }
                }
            }
            Node::Object(entries) => {
                let map = value.as_object_mut().ok_or(UNSAFE)?;
                for (k, child) in entries {
                    let key = k.value.as_str();
                    let replacement = match scope {
                        Definitions if key == self.old => Some(self.new.to_owned()),
                        PropertyMap => self.key(key)?,
                        _ => None,
                    };
                    let mode = match (scope, key) {
                        (Root, "formulas") => Definitions,
                        (Root, "views") => Views,
                        (Root, "properties")
                        | (View, "summaries" | "columnSize" | "column_size") => PropertyMap,
                        (Root | View, "filters") | (Filters, _) => Filters,
                        (View, "order" | "image") | (Group, "property") => Property,
                        (View, "sort" | "groupBy") => Group,
                        (Definitions, _) => Expression,
                        _ => Other,
                    };
                    let current = map.get_mut(key).ok_or(UNSAFE)?;
                    if mode != Other {
                        if matches!(scope, Root | View) && mode == Filters {
                            Expr::filter(current, 0)?;
                        }
                        let before = self.expressions;
                        self.walk(child, current, mode)?;
                        if before != self.expressions {
                            if scope == Root {
                                self.shared = true;
                            }
                            if scope == Definitions {
                                self.dependents.push(key.to_owned());
                            }
                        }
                    }
                    if let Some(next) = replacement {
                        if map.contains_key(&next) {
                            return Err(format!("Поле {next} уже есть"));
                        }
                        self.patch(k, key, &next, false)?;
                        let item = map.remove(key).ok_or(UNSAFE)?;
                        map.insert(next, item);
                    }
                }
            }
        }
        Ok(())
    }
}

impl Vault {
    pub fn plan_base_rename_formula(
        &self,
        path: &str,
        doc: &Document,
        name: &str,
        new: &str,
    ) -> Result<RenamePlan> {
        let (rev, _) = doc.origin.as_ref().ok_or("Откройте файл базы")?;
        let raw = &doc.source;
        if !self.is_base(path) || self.revision(path, raw.as_bytes()) != *rev || doc.table.is_err()
        {
            return Err("Обновите базу и откройте поддерживаемое представление".into());
        }
        Self::rename_formula_update(path, doc, name, new, rev)
    }

    pub(super) fn rename_formula_update(
        path: &str,
        doc: &Document,
        name: &str,
        new: &str,
        rev: &str,
    ) -> Result<RenamePlan> {
        let raw = &doc.source;
        if new.is_empty()
            || new.trim() != new
            || new.chars().any(char::is_control)
            || new.chars().count() > 128
            || new.starts_with("formula.")
        {
            return Err("Укажите имя до 128 символов без префикса formula.".into());
        }
        if name == new {
            return Err("Имя не изменилось".into());
        }
        let definitions = doc.base_formulas()?;
        if !definitions.contains_key(name) {
            return Err("Формула отсутствует".into());
        }
        let lower = new.to_lowercase();
        if definitions
            .keys()
            .any(|k| k != name && k.to_lowercase() == lower)
        {
            return Err("Формула с таким именем уже есть".into());
        }
        let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        if source.replace("\r\n", "\n").contains(['\r', '\0'])
            || source.contains("\r\n")
                && source.matches('\n').count() != source.matches("\r\n").count()
        {
            return Err("Для записи нужны единые окончания строк".into());
        }
        let mut expected: Value = parse(source)?;
        let extra = fields(&expected);
        let located: Spanned<Node> = parse(source)?;
        let mut change = Change {
            source,
            old: name,
            new,
            from: format!("formula.{name}"),
            to: format!("formula.{new}"),
            patches: Vec::new(),
            views: Vec::new(),
            shared: false,
            dependents: Vec::new(),
            inserted: 0,
            expressions: 0,
        };
        change.walk(&located, &mut expected, Scope::Root)?;
        let defs: BTreeMap<String, Value> =
            serde_json::from_value(expected["formulas"].clone()).map_err(err)?;
        if defs.contains_key(name) || !defs.contains_key(new) {
            return Err(UNSAFE.into());
        }
        Plan::default().check(&Expr::Key(change.to.clone()), &defs, 0)?;
        if change.shared {
            change
                .views
                .extend(FormulaCatalog::read(&expected)?.affected(new));
            change.views.sort_unstable();
            change.views.dedup();
        }
        change.patches.sort_by_key(|(span, _)| span.start);
        let mut replacement = raw[..raw.len() - source.len()].to_owned();
        let mut cursor = 0;
        for (span, text) in change.patches {
            replacement.push_str(source.get(cursor..span.start).ok_or(UNSAFE)?);
            replacement.push_str(&text);
            if replacement.len() > 1_048_576 {
                return Err("Превышен лимит 1 МиБ".into());
            }
            cursor = span.end;
        }
        replacement.push_str(&source[cursor..]);
        if replacement.len() > 1_048_576
            || parse::<Value>(replacement.trim_start_matches('\u{feff}'))? != expected
        {
            return Err(UNSAFE.into());
        }
        let views = change
            .views
            .iter()
            .map(|i| format!("{} · {}", i + 1, doc.views[*i]))
            .collect::<Vec<_>>()
            .join(", ");
        let mut summary = format!("{} · изменено выражений {}", change.to, change.expressions);
        if !change.dependents.is_empty() {
            summary.push_str(&format!(
                "\nЗависимые формулы · {}",
                change.dependents.join(", ")
            ));
        }
        if !views.is_empty() {
            summary.push_str(&format!("\nПроверка представлений · {views}"));
        }
        Ok(RenamePlan {
            remap: Some(PositionChange::FormulaViews(change.views)),
            path: path.into(),
            rev: rev.to_owned(),
            original: raw.clone(),
            replacement,
            extra,
            old: change.from,
            new: summary,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn expressions_only_rewrite_the_formula_namespace() {
        let s = r#"if(formula.cost > 0, formula["cost"], "formula.cost")"#;
        let result = Parser::rename_formula(s, "cost", "Моя цена")
            .unwrap()
            .unwrap();
        assert_eq!(
            result,
            r#"if(formula["Моя цена"] > 0, formula["Моя цена"], "formula.cost")"#
        );
        for literal in [
            "formula.costly",
            "note.cost",
            "note.formula.cost",
            r#""formula.cost""#,
        ] {
            assert!(
                Parser::rename_formula(literal, "cost", "unit")
                    .unwrap()
                    .is_none()
            );
        }
        assert!(Parser::rename_formula("formula.cost + formula.unit", "cost", "unit").is_err());
    }

    #[test]
    fn plan_tracks_keys_across_views_without_touching_literals_or_comments() {
        let source = r#"formulas:
  cost: '1' # formula.cost
  total: 'formula.cost + formula["cost"]'
properties:
  formula.cost: {displayName: 'formula.cost'}
filters:
  and:
    - 'formula.cost > 0'
extra: formula.cost
views:
  - type: table
    name: A
    order: [file.name, formula.cost, formula.total]
    columnSize: {formula.cost: 140}
    sort: [{property: formula.cost, direction: ASC}]
  - type: table
    name: B
    groupBy: {property: formula.cost}
    filters: 'formula.cost == 1'
    order: [formula.cost]
    summaries: {formula.cost: Sum}
"#;
        let raw = format!("\u{feff}{}", source.replace('\n', "\r\n"));
        let dir = tempfile::tempdir().unwrap();
        let path = "A.base";
        let file = dir.path().join(path);
        fs::write(&file, &raw).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let doc = vault.base(path, 0, || false).unwrap();
        for duplicate in ["cost", "TOTAL", "formula.unit", " unit"] {
            assert!(
                vault
                    .plan_base_rename_formula(path, &doc, "cost", duplicate)
                    .is_err()
            );
        }
        let plan = vault
            .plan_base_rename_formula(path, &doc, "cost", "Моя цена")
            .unwrap();
        let text = plan.preview();
        assert!(text.starts_with("\u{feff}formulas:\r\n"));
        assert!(text.contains("'1' # formula.cost\r\n"));
        assert!(!text.replace("\r\n", "").contains('\n'));
        let v: Value = parse(text.trim_start_matches('\u{feff}')).unwrap();
        let key = "formula.Моя цена";
        assert_eq!(v["formulas"]["Моя цена"], "1");
        assert_eq!(
            v["formulas"]["total"],
            r#"formula["Моя цена"] + formula["Моя цена"]"#
        );
        assert_eq!(v["properties"][key]["displayName"], "formula.cost");
        assert_eq!(v["extra"], "formula.cost");
        assert_eq!(v["filters"]["and"][0], r#"formula["Моя цена"] > 0"#);
        assert_eq!(v["views"][0]["order"][1], key);
        assert_eq!(v["views"][0]["columnSize"][key], 140);
        assert_eq!(v["views"][0]["sort"][0]["property"], key);
        assert_eq!(v["views"][1]["groupBy"]["property"], key);
        assert_eq!(v["views"][1]["summaries"][key], "Sum");
        assert!(plan.fields().iter().any(|k| k == "extra"));
        assert!(vault.apply_base_rename(&plan, false).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), raw);
        let external = format!("{raw}# external\r\n");
        fs::write(&file, &external).unwrap();
        assert!(vault.apply_base_rename(&plan, true).is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), external);
    }
}
