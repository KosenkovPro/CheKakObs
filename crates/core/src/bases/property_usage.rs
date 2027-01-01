//! Inspect definitions only. Never run a formula or resolve a link for a preview.
use super::{Definition, Expr, Value, Vault, View, rename};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct PropertyUsage {
    pub matches: Vec<String>,
    pub searches: Vec<String>,
    pub incomplete: Vec<String>,
    pub omitted: usize,
}

struct Check<'a> {
    keys: [&'a str; 2],
    places: BTreeSet<String>,
    incomplete: bool,
}
impl Check<'_> {
    fn touches_tags(&self) -> bool {
        self.keys.iter().any(|k| matches!(*k, "tag" | "tags"))
    }
    fn property(&self, raw: &str) -> bool {
        let name = raw.strip_prefix("this.").unwrap_or(raw);
        if name.starts_with("file.") || name.starts_with("formula.") {
            return name == "file.properties" || (name == "file.tags" && self.touches_tags());
        }
        self.keys.contains(
            &name
                .strip_prefix("note.")
                .unwrap_or(name)
                .to_lowercase()
                .as_str(),
        )
    }

    fn selects(&mut self, key: &Expr) -> bool {
        let mut hit = false;
        let complete = key.property_keys(&mut |name| {
            hit |= self.keys.contains(&name.to_lowercase().as_str());
        });
        self.incomplete |= !complete;
        hit
    }

    fn reads(&mut self, expr: &Expr) -> bool {
        match expr {
            Expr::Const(_) | Expr::Pattern(_) => false,
            Expr::Key(key) => self.property(key),
            Expr::Call(op, args) => {
                // Reading a single key does not consume every property. Still
                // visit the expression selecting a linked file or a dynamic name.
                if matches!(op.as_str(), "field" | "index" | "contains")
                    && let [owner, key] = args.as_slice()
                {
                    let direct = matches!(owner, Expr::Key(k) if matches!(k.as_str(), "file.properties" | "this.file.properties"));
                    let linked = if let Expr::Call(method, parts) = owner
                        && matches!(method.as_str(), "field" | "index")
                        && let [
                            file @ Expr::Call(name, _),
                            Expr::Const(Value::String(field)),
                        ] = parts.as_slice()
                        && matches!(name.as_str(), "file" | "asFile")
                        && field == "properties"
                    {
                        Some(file)
                    } else {
                        None
                    };
                    if direct || linked.is_some() {
                        let referenced = linked.is_some_and(|expr| self.reads(expr));
                        let selected = self.selects(key);
                        let selector = self.reads(key);
                        return referenced || selected || selector;
                    }
                }
                let mut hit = false;
                match op.as_str() {
                    "file.hasProperty" | "this.file.hasProperty" | "hasProperty" => {
                        if let Some(key) = args.last() {
                            hit = self.selects(key);
                        } else {
                            self.incomplete = true;
                        }
                    }
                    "file.hasTag" | "this.file.hasTag" | "hasTag" => hit = self.touches_tags(),
                    "field" | "index" => match args.last() {
                        Some(Expr::Const(Value::String(s))) if s == "properties" => hit = true,
                        Some(Expr::Const(Value::String(s))) if s == "tags" => {
                            hit = self.touches_tags()
                        }
                        Some(Expr::Const(_)) => {}
                        _ => self.incomplete = true,
                    },
                    _ => {}
                }
                for arg in args {
                    hit |= self.reads(arg);
                }
                hit
            }
        }
    }

    fn expression(&mut self, value: &Value, place: String) {
        match Expr::filter(value, 0) {
            Ok(expr) => {
                if self.reads(&expr) {
                    self.places.insert(place);
                }
            }
            Err(_) => self.incomplete = true,
        }
    }

    fn definition(&mut self, source: &str) {
        self.incomplete = true;
        if source.len() > 1_048_576 {
            return;
        }
        let Ok(raw) = rename::parse::<Value>(source.trim_start_matches('\u{feff}')) else {
            return;
        };
        let unknown = !rename::fields(&raw).is_empty();
        let Ok(def) = serde_json::from_value::<Definition>(raw) else {
            return;
        };
        self.incomplete = unknown || def.views.len() > 128;
        if def.properties.keys().any(|k| self.property(k)) {
            self.places.insert("настройки свойства".into());
        }
        self.expression(&def.filters, "общий фильтр".into());
        for (name, value) in def.formulas {
            if !value.is_string() {
                self.incomplete = true;
                continue;
            }
            self.expression(
                &value,
                format!("формула «{}»", name.chars().take(80).collect::<String>()),
            );
        }
        for (i, value) in def.views.into_iter().take(128).enumerate() {
            let Ok(view) = serde_json::from_value::<View>(value) else {
                self.incomplete = true;
                continue;
            };
            let title = format!(
                "{} «{}»",
                i + 1,
                view.name.chars().take(80).collect::<String>()
            );
            self.expression(&view.filters, format!("{title} · фильтр"));
            for (hit, place) in [
                (view.order.iter().any(|s| self.property(s)), "столбцы"),
                (
                    view.sort.iter().any(|g| self.property(&g.property)),
                    "сортировка",
                ),
                (
                    view.group_by.is_some_and(|g| self.property(&g.property)),
                    "группировка",
                ),
                (
                    view.image.as_ref().is_some_and(|k| self.property(k)),
                    "обложка",
                ),
                (view.summaries.keys().any(|k| self.property(k)), "сводки"),
                (
                    view.column_size
                        .as_object()
                        .is_some_and(|m| m.keys().any(|k| self.property(k))),
                    "ширина столбцов",
                ),
            ] {
                if hit {
                    self.places.insert(format!("{title} · {place}"));
                }
            }
        }
    }
}

impl PropertyUsage {
    pub(crate) const LIMIT: usize = 256;
    pub(crate) fn warn(&mut self, place: &str) {
        if self.incomplete.len() < Self::LIMIT {
            self.incomplete.push(place.into());
        } else {
            self.omitted += 1;
        }
    }
    pub(crate) fn inspect(&mut self, keys: [&str; 2], path: &str, source: Option<&str>) {
        let mut check = Check {
            keys,
            places: Default::default(),
            incomplete: true,
        };
        if let Some(source) = source {
            check.definition(source);
        }
        if check.incomplete {
            self.warn(path);
        }
        for place in check.places {
            if self.matches.len() < Self::LIMIT {
                self.matches.push(format!("{path} · {place}"));
            } else {
                self.omitted += 1;
            }
        }
    }
}
impl Vault {
    pub(crate) fn property_usage(
        &self,
        keys: [&str; 2],
        cancel: impl Fn() -> bool,
    ) -> crate::Result<PropertyUsage> {
        let mut usage = PropertyUsage::default();
        for path in &self.bases {
            if cancel() {
                return Err("Просмотр отменён".into());
            }
            usage.inspect(keys, path, self.read_definition(path).ok().as_deref());
        }
        Ok(usage)
    }
}
