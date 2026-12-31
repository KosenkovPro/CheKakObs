//! Query-local projections of indexed files. Never open a path from a formula directly.
use super::super::{RowWatch, outgoing::Links};
use super::*;
use crate::index::{Scan, Stamp};

pub(super) fn object(path: &str) -> Value {
    serde_json::json!({"$file": path})
}

#[derive(Default)]
pub(super) struct Cache {
    watch: RowWatch,
    scan: Scan,
    bytes: usize,
    metadata: BTreeMap<String, Option<Stamp>>,
    props: BTreeMap<String, Value>,
    bodies: BTreeMap<String, (Vec<String>, Links)>,
    pub(super) need_incoming: bool,
    incoming: BTreeMap<String, Value>,
}

impl Cache {
    fn charge(&mut self, path: &str, size: usize) -> Result<()> {
        self.bytes += 192 + path.len() + size;
        if self.bytes > 64 * 1024 * 1024 {
            return Err("Данные связанных файлов Bases превысили 64 МиБ".into());
        }
        Ok(())
    }

    fn fields(&mut self, file: &mut File<'_>) -> Result<&Value> {
        let path = file.path;
        if !self.props.contains_key(path) {
            self.watch
                .load(file, file.vault, false, false, Some(&mut self.scan))?;
            if file.incomplete_yaml {
                return Err(format!("Не удалось прочитать свойства · {path}"));
            }
            let fields = Value::Object(std::mem::take(&mut file.props).into_iter().collect());
            self.charge(path, weight(&fields, 0)?)?;
            self.props.insert(path.into(), fields);
        }
        Ok(&self.props[path])
    }

    fn body(&mut self, file: &mut File<'_>) -> Result<&(Vec<String>, Links)> {
        let path = file.path;
        if !self.bodies.contains_key(path) {
            self.watch
                .load(file, file.vault, true, true, Some(&mut self.scan))?;
            let tags = std::mem::take(&mut file.tags);
            let links = std::mem::take(&mut file.links);
            self.charge(
                path,
                links.cost() + tags.iter().map(|t| t.len() + 32).sum::<usize>(),
            )?;
            self.bodies.insert(path.into(), (tags, links));
        }
        Ok(&self.bodies[path])
    }
}

impl Plan {
    pub(in crate::bases) fn linked_incoming(
        &mut self,
        incoming: &BTreeMap<&str, Vec<&str>>,
    ) -> Result<()> {
        let cache = self.linked.get_mut();
        if cache.need_incoming {
            for (&path, list) in incoming {
                let value = Value::Array(list.iter().copied().map(Value::from).collect());
                cache.charge(path, weight(&value, 0)?)?;
                cache.incoming.insert(path.into(), value);
            }
        }
        Ok(())
    }

    pub(in crate::bases) fn finish_linked(&mut self, watch: &mut RowWatch) {
        watch.merge_rows(std::mem::take(&mut self.linked.get_mut().watch));
    }
}

impl Eval<'_> {
    fn local_path(&self, value: &Value) -> Option<String> {
        let vault = self.file.vault;
        let known = |p: &str| {
            vault.paths.contains(p)
                || vault.canvases.contains(p)
                || vault.assets.contains(p)
                || vault.bases.contains(p)
        };
        if let Some(p) = computed::file_path(value).or_else(|| computed::path(value)) {
            return known(p).then(|| p.to_owned());
        }
        let raw = value.as_str()?;
        if known(raw) {
            return Some(raw.into());
        }
        let (p, _) = self.file.target(raw)?;
        known(&p).then_some(p)
    }

    pub(super) fn linked_field(&self, path: &str, key: &str) -> Result<Value> {
        let v = self.file.vault;
        let mut file = File::new(path, v);
        let mut cache = self.plan.linked.borrow_mut();
        match key {
            "properties" => Ok(cache.fields(&mut file)?.clone()),
            "tags" => Ok(Value::Array(
                cache
                    .body(&mut file)?
                    .0
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            )),
            "links" => Ok(cache.body(&mut file)?.1.value()),
            "backlinks" if cache.need_incoming => Ok(cache
                .incoming
                .get(path)
                .cloned()
                .unwrap_or_else(|| Value::Array(vec![]))),
            "size" | "ctime" | "mtime" => {
                if let Some(stamp) = cache.metadata.get(path) {
                    file.stamp = *stamp;
                } else {
                    cache.charge(path, 64)?;
                    let Cache { watch, scan, .. } = &mut *cache;
                    watch.metadata(&mut file, v, scan);
                    cache.metadata.insert(path.into(), file.stamp);
                }
                Ok(file.value(&format!("file.{key}")))
            }
            "path" | "name" | "basename" | "ext" | "folder" => {
                Ok(file.value(&format!("file.{key}")))
            }
            _ => Err(format!("Не поддерживается свойство файла · {key}")),
        }
    }

    pub(super) fn linked_call(
        &mut self,
        a: Value,
        op: &str,
        args: &[Expr],
        depth: usize,
    ) -> Result<Value> {
        let bad = || format!("Недопустимые аргументы · {op}");
        if a.is_null() {
            return Ok(Value::Null);
        }
        if !matches!(op, "file" | "asFile" | "linksTo") && computed::file_path(&a).is_none() {
            return Err(bad());
        }
        let Some(path) = self.local_path(&a) else {
            return Ok(if op == "linksTo" {
                false.into()
            } else {
                Value::Null
            });
        };
        if matches!(op, "file" | "asFile") {
            return Ok(object(&path));
        }
        let mut file = File::new(&path, self.file.vault);
        // Evaluate nested calls before borrowing the shared cache.
        let arg = args
            .first()
            .map(|e| self.eval(e, depth))
            .transpose()?
            .unwrap_or_default();
        if op == "asLink" {
            return computed::make(
                &file,
                None,
                if arg.is_null() {
                    None
                } else {
                    Some(arg.as_str().ok_or_else(bad)?)
                },
            );
        }
        if matches!(op, "linksTo" | "hasLink") {
            if arg.is_null() {
                return Ok(false.into());
            }
            let mut cache = self.plan.linked.borrow_mut();
            let links = &cache.body(&mut file)?.1;
            let name = computed::file_path(&arg)
                .or_else(|| computed::path(&arg))
                .or_else(|| arg.as_str())
                .ok_or_else(bad)?;
            let target = if computed::path(&arg).is_some() {
                format!("{name}{}", computed::fragment(&arg))
            } else {
                name.into()
            };
            return Ok(links.has_target(&file, &target).into());
        }
        let name = arg.as_str().ok_or_else(bad)?;
        match op {
            "hasProperty" => Ok(self
                .plan
                .linked
                .borrow_mut()
                .fields(&mut file)?
                .get(name)
                .is_some()
                .into()),
            "inFolder" => {
                let f = name.trim_matches('/');
                Ok((f.is_empty()
                    || file.folder == f
                    || file
                        .folder
                        .strip_prefix(f)
                        .is_some_and(|s| s.starts_with('/')))
                .into())
            }
            "hasTag" => {
                let mut has = |s: &str| -> Result<bool> {
                    let needle = s.trim_start_matches('#').to_lowercase();
                    Ok(self
                        .plan
                        .linked
                        .borrow_mut()
                        .body(&mut file)?
                        .0
                        .iter()
                        .any(|tag| {
                            tags::matches(&tag.trim_start_matches('#').to_lowercase(), &needle)
                        }))
                };
                if has(name)? {
                    return Ok(true.into());
                }
                for e in &args[1..] {
                    if has(self.eval(e, depth)?.as_str().ok_or_else(bad)?)? {
                        return Ok(true.into());
                    }
                }
                Ok(false.into())
            }
            _ => Err(bad()),
        }
    }
}
