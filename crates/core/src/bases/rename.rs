use super::{Document, Result, Value, Vault, err};
use serde::Deserialize;

#[derive(Deserialize)]
struct Names {
    views: Vec<Named>,
}
#[derive(Deserialize)]
struct Named {
    name: serde_saphyr::Spanned<String>,
}

pub struct RenamePlan {
    path: String,
    rev: String,
    original: String,
    replacement: String,
    old: String,
    new: String,
    extra: Vec<String>,
}
impl RenamePlan {
    /// The reviewed patch changes only a title, so column indices, sort and
    /// offsets still describe the same view. Unrelated revisions stay stale.
    pub fn migrate_position(&self, state: &mut crate::BaseState) {
        if state.path == self.path
            && let Some(pos) = &mut state.position
            && pos.revision == super::position_revision(&self.original, state.view)
        {
            pos.revision = super::position_revision(&self.replacement, state.view);
        }
    }

    pub fn before(&self) -> &str {
        &self.old
    }
    pub fn after(&self) -> &str {
        &self.new
    }
    pub fn fields(&self) -> &[String] {
        &self.extra
    }
    pub fn preview(&self) -> &str {
        &self.replacement
    }
}
fn parse<T: serde::de::DeserializeOwned>(yaml: &str) -> Result<T> {
    let mut options = serde_saphyr::Options::default();
    options.merge_keys = serde_saphyr::MergeKeyPolicy::Error;
    options.alias_limits.max_alias_expansions_per_anchor = 0;
    options.reject_unsupported_tags = true;
    serde_saphyr::from_str_with_options(yaml, options).map_err(err)
}
fn fields(root: &Value) -> Vec<String> {
    let mut out = vec![];
    let mut check = |v: &Value, prefix: &str, keys: &[&str]| {
        if let Some(obj) = v.as_object() {
            for name in obj.keys().filter(|k| !keys.contains(&k.as_str())) {
                out.push(format!("{prefix}{name}"));
            }
        }
    };
    check(root, "", &["filters", "properties", "formulas", "views"]);
    if let Some(props) = root["properties"].as_object() {
        for (k, v) in props {
            check(v, &format!("properties.{k}."), &["displayName"])
        }
    }
    for (i, v) in root["views"].as_array().into_iter().flatten().enumerate() {
        check(
            v,
            &format!("views[{i}]."),
            &[
                "name",
                "type",
                "filters",
                "order",
                "limit",
                "groupBy",
                "groupOrder",
                "sort",
                "summaries",
                "cardSize",
                "imageAspectRatio",
                "imageFit",
                "image",
                "markers",
                "indentProperties",
                "separator",
            ],
        );
        check(
            &v["groupBy"],
            &format!("views[{i}].groupBy."),
            &["property", "direction"],
        );
        for (j, item) in v["sort"].as_array().into_iter().flatten().enumerate() {
            check(
                item,
                &format!("views[{i}].sort[{j}]."),
                &["property", "direction"],
            );
        }
    }
    out
}
fn title_parts(raw: &str, index: usize) -> Option<(&str, String, &str)> {
    let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let names: Names = parse(source).ok()?;
    let field = &names.views.get(index)?.name;
    let span = field.defined.span();
    let start = raw.len() - source.len() + span.byte_offset()? as usize;
    let end = start + span.byte_len()? as usize;
    if parse::<Value>(raw.get(start..end)?).ok()? != Value::String(field.value.clone()) {
        return None;
    }
    Some((raw.get(..start)?, field.value.clone(), raw.get(end..)?))
}

impl Vault {
    /// Only offer a title. The caller must still prepare and review a fresh rename.
    pub fn previous_base_name(
        &self,
        path: &str,
        index: usize,
        current: &str,
    ) -> Result<Option<String>> {
        use std::{fs, io::Read};
        if !self.is_base(path) || !self.snapshots_enabled() {
            return Ok(None);
        }
        let dir = self.state_dir("base-history", &self.checked_entry(path)?)?;
        if !dir.try_exists().map_err(err)? {
            return Ok(None);
        }
        let dir = dir.canonicalize().map_err(err)?;
        let Some((before, name, after)) = title_parts(current, index) else {
            return Ok(None);
        };
        let mut files = fs::read_dir(&dir)
            .map_err(err)?
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if p.extension()? != "base" || !e.file_type().ok()?.is_file() {
                    return None;
                }
                Some((e.metadata().ok()?.modified().ok()?, p))
            })
            .collect::<Vec<_>>();
        files.sort_unstable_by(|a, b| b.cmp(a));
        let mut budget = 16 * 1024 * 1024;
        for (_, file) in files.into_iter().take(64) {
            if budget < 1_048_577 {
                break;
            }
            if file.canonicalize().ok().as_ref() != Some(&file) {
                continue;
            }
            let Ok(f) = fs::File::open(&file) else {
                continue;
            };
            let mut raw = Vec::new();
            let read = f.take(1_048_577).read_to_end(&mut raw);
            budget -= raw.len();
            if read.is_err()
                || raw.len() > 1_048_576
                || !file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&format!("{}-", self.revision(path, &raw))))
            {
                continue;
            }
            if let Ok(raw) = std::str::from_utf8(&raw)
                && raw.starts_with(before)
                && raw.ends_with(after)
                && let Some((prefix, old, suffix)) = title_parts(raw, index)
                && before == prefix
                && after == suffix
                && old != name
                && old.trim() == old
            {
                return Ok(Some(old));
            }
        }
        Ok(None)
    }

    pub fn plan_base_rename(&self, path: &str, doc: &Document, name: &str) -> Result<RenamePlan> {
        let (rev, index) = doc.origin.as_ref().ok_or("Нужен файл базы")?;
        if !self.is_base(path)
            || self.revision(path, doc.source.as_bytes()) != *rev
            || doc.table.is_err()
        {
            return Err("Обновите базу и выберите поддерживаемое представление".into());
        }
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 128 || name.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{2028}'|'\u{2029}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        }) {
            return Err("Укажите имя до 128 символов в одну строку".into());
        }
        let raw = &doc.source;
        let normalized = raw.replace("\r\n", "\n");
        if normalized.contains(['\0', '\r'])
            || (raw.contains("\r\n") && raw.matches('\n').count() != raw.matches("\r\n").count())
        {
            return Err("Для переименования нужны UTF-8 и единые окончания строк".into());
        }
        let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut expected: Value = parse(source)?;
        let names: Names = parse(source)?;
        let field = &names.views.get(*index).ok_or("Нет представления")?.name;
        if names.views.iter().any(|v| {
            v.name.value.to_lowercase() == name.to_lowercase() && v.name.value != field.value
        }) || names
            .views
            .iter()
            .filter(|v| v.name.value == field.value)
            .count()
            != 1
            || name == field.value
        {
            return Err("Нужно новое уникальное имя".into());
        }
        let unsupported = "Нельзя однозначно заменить имя в этом YAML";
        let span = field.defined.span();
        let start = span.byte_offset().ok_or(unsupported)? as usize;
        let end = start + span.byte_len().ok_or(unsupported)? as usize;
        let token = source.get(start..end).ok_or(unsupported)?;
        if token.contains(['\n', '\r'])
            || token.starts_with(['&', '*', '!', '|', '>'])
            || token.trim() != token
            || parse::<Value>(token)? != Value::String(field.value.clone())
            || expected["views"][*index]["name"] != field.value
        {
            return Err(unsupported.into());
        }
        let extra = fields(&expected);
        expected["views"][*index]["name"] = name.into();
        let mut replacement = raw.clone();
        let offset = raw.len() - source.len();
        replacement.replace_range(
            offset + start..offset + end,
            &serde_json::to_string(name).map_err(err)?,
        );
        if replacement.len() > 1_048_576
            || parse::<Value>(replacement.strip_prefix('\u{feff}').unwrap_or(&replacement))?
                != expected
        {
            return Err(unsupported.into());
        }
        Ok(RenamePlan {
            path: path.into(),
            rev: rev.clone(),
            original: raw.clone(),
            old: field.value.clone(),
            new: name.into(),
            replacement,
            extra,
        })
    }

    pub fn apply_base_rename(&self, plan: &RenamePlan, reviewed: bool) -> Result<()> {
        if !reviewed {
            return Err("Проверьте исходник и дополнительные поля".into());
        }
        self.write_document(
            &plan.path,
            &plan.rev,
            None,
            crate::DocumentKind::Base,
            |_| Ok(plan.replacement.clone()),
        )
        .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn failed_data_and_backup_writes_leave_base_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = "A.base";
        let f = dir.path().join(path);
        let raw = "views:\n  - type: table\n    name: First\n  - type: list\n    name: Second\n";
        fs::write(&f, raw).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let doc = v.base(path, 1, || false).unwrap();
        let plan = v.plan_base_rename(path, &doc, "Другое").unwrap();
        let dest = v
            .state_dir("base-history", &v.checked_entry(path).unwrap())
            .unwrap();
        for (limit, sync) in [
            (2, None),
            (plan.preview().len() + 1, None),
            (usize::MAX, Some(0)),
            (usize::MAX, Some(1)),
        ] {
            crate::WRITE_LIMIT.set(limit);
            crate::FAIL_SYNC.set(sync);
            let result = v.apply_base_rename(&plan, true);
            crate::WRITE_LIMIT.set(usize::MAX);
            crate::FAIL_SYNC.set(None);
            assert!(result.is_err());
            assert_eq!(fs::read(&f).unwrap(), raw.as_bytes());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
        v.apply_base_rename(&plan, true).unwrap();
        assert_eq!(
            fs::read_to_string(&f).unwrap(),
            raw.replace("Second", "\"Другое\"")
        );
        let copies = fs::read_dir(dest)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|s| s == "base"))
            .collect::<Vec<_>>();
        assert_eq!(copies.len(), 1);
        assert_eq!(fs::read(&copies[0]).unwrap(), raw.as_bytes());
        assert!(v.save(path, "", "bad").is_err());
        let previous = |i, s: &str| v.previous_base_name(path, i, s).unwrap();
        assert_eq!(previous(1, plan.preview()).as_deref(), Some("Second"));
        assert_eq!(previous(0, plan.preview()), None);
        assert_eq!(previous(1, &format!("{}#new", plan.preview())), None);
        fs::write(&copies[0], raw.replace("Second", "Changed")).unwrap();
        assert_eq!(previous(1, plan.preview()), None);
    }
}
