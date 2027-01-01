use super::{Document, Result, Value, Vault, err};
use serde::Deserialize;
mod appearance;
pub use appearance::Appearance;
mod catalog;
pub use catalog::{FormulaCatalog, FormulaInfo};
mod columns;
mod filters;
mod formula_name;
mod formulas;
pub use formulas::{EmbeddedEdit, FormulaChange};
mod grouping;
mod history;
pub use history::{BaseLinkCheck, BaseSnapshot};
mod titles;
pub use grouping::Grouping;
mod patch;
mod reorder;
mod sorting;
mod summaries;
pub(super) mod width;
pub use columns::Columns;
pub use filters::{FilterPreview, Filters};

#[derive(Deserialize)]
struct Names {
    views: Vec<Named>,
}
#[derive(Deserialize)]
struct Named {
    #[serde(default)]
    name: Option<serde_saphyr::Spanned<String>>,
    #[serde(default, rename = "type")]
    kind: Option<serde_saphyr::Spanned<String>>,
}

#[derive(Clone, Copy)]
pub enum ViewChange<'a> {
    Add {
        name: &'a str,
        kind: Option<&'a str>,
    },
    Rename(&'a str),
    Move(usize),
    Remove,
}

enum PositionChange {
    Added,
    AssignedName,
    Rename,
    Restore(BaseSnapshot, history::RestoreViews),
    Columns(usize, Vec<Option<usize>>),
    FormulaViews(Vec<usize>),
    FormulaColumns(std::collections::BTreeMap<usize, Vec<Option<usize>>>),
    Sort(usize),
    FirstPage(usize),
    Width(usize),
    Titles,
    Filters {
        index: usize,
        common: bool,
    },
    Views {
        from: usize,
        to: usize,
    },
    Remove {
        name: String,
        index: usize,
        fallback: usize,
        bytes: std::ops::Range<usize>,
    },
}
pub struct RenamePlan {
    remap: Option<PositionChange>,
    path: String,
    rev: String,
    original: String,
    replacement: String,
    old: String,
    new: String,
    extra: Vec<String>,
}
impl RenamePlan {
    pub fn removed_view(&self) -> Option<&str> {
        match &self.remap {
            Some(PositionChange::Remove { bytes, .. }) => self.original.get(bytes.clone()),
            _ => None,
        }
    }

    fn migrate_display(&self, state: &mut crate::BaseState) {
        let Some(mut saved) = state.display.take() else {
            return;
        };
        // A whole-file restore can replace every column with unrelated data.
        if matches!(self.remap, Some(PositionChange::Restore(..)))
            || saved.revision != blake3::hash(self.original.as_bytes()).to_hex().as_str()
        {
            return;
        }
        saved.positions.retain_mut(|(index, pos)| {
            let old = *index;
            match &self.remap {
                Some(PositionChange::Views { from, to }) => {
                    *index = reorder::new_index(old, *from, *to)
                }
                Some(PositionChange::Remove { index: removed, .. }) if old == *removed => {
                    return false;
                }
                Some(PositionChange::Remove { index: removed, .. }) if old > *removed => {
                    *index -= 1
                }
                _ => {}
            }
            self.remap_view_position(pos, old, *index);
            true
        });
        saved.views.retain_mut(|view| {
            let mapping = match &self.remap {
                Some(PositionChange::Views { from, to }) => {
                    view.index = reorder::new_index(view.index, *from, *to);
                    None
                }
                Some(PositionChange::Remove { index, .. }) => {
                    if view.index == *index {
                        return false;
                    }
                    if view.index > *index {
                        view.index -= 1;
                    }
                    None
                }
                Some(PositionChange::Columns(index, mapping)) if *index == view.index => {
                    Some(mapping)
                }
                Some(PositionChange::FormulaColumns(mappings)) => mappings.get(&view.index),
                _ => None,
            };
            if let Some(mapping) = mapping {
                view.columns = view
                    .columns
                    .iter()
                    .filter_map(|&(old, mode)| Some((mapping.get(old).copied().flatten()?, mode)))
                    .collect();
                view.columns.sort_unstable_by_key(|&(col, _)| col);
            }
            view.changed()
        });
        saved.views.sort_unstable_by_key(|view| view.index);
        if saved.valid() {
            saved.revision = blake3::hash(self.replacement.as_bytes())
                .to_hex()
                .to_string();
            state.display = Some(saved);
        }
    }

    /// Column edits follow the property key even when headings coincide.
    /// Return false if the tab belongs to a different file or snapshot.
    pub fn migrate_position(&self, state: &mut crate::BaseState) -> bool {
        if state.path != self.path
            || super::TabRequest::saved(state).is_some_and(|request| {
                !request.matches_source(&self.original, state.view, &self.rev)
            })
        {
            return false;
        }
        state.view_revision = None;
        self.migrate_display(state);
        if matches!(&self.remap, Some(PositionChange::Rename))
            && state.view_name.as_ref() == Some(&self.old)
        {
            state.view_name = super::valid_saved_name(&self.new).then(|| self.new.clone());
        }
        if let Some(PositionChange::Restore(_, views)) = &self.remap {
            state.view_name = None;
            state.view = views.positions.get(state.view).copied().unwrap_or(0);
            state.position = None;
            return true;
        }
        let old_index = state.view;
        if let Some(PositionChange::Views { from, to }) = &self.remap {
            state.view = reorder::new_index(old_index, *from, *to);
        }
        if let Some(PositionChange::Remove {
            name,
            index,
            fallback,
            ..
        }) = &self.remap
        {
            // A closed tab may have missed an external reorder.
            if state
                .view_name
                .as_ref()
                .map_or(old_index == *index, |n| n == name)
            {
                state.view_name = None;
                state.view = *fallback;
                state.position = None;
                return true;
            }
            if old_index > *index {
                state.view -= 1;
            }
        }
        if let Some(pos) = &mut state.position {
            self.remap_view_position(pos, old_index, state.view);
        }
        true
    }

    fn remap_view_position(&self, pos: &mut super::Position, old_index: usize, new_index: usize) {
        if pos.revision != super::position_revision(&self.original, old_index) {
            return;
        }
        if matches!(
            &self.remap,
            Some(PositionChange::Filters { common: true, .. })
        ) || matches!(&self.remap,Some(PositionChange::FirstPage(index) | PositionChange::Filters { index, .. }) if *index == new_index)
        {
            pos.page = 0;
            pos.scroll = [0; 2];
        }
        if let Some(PositionChange::Sort(index)) = &self.remap
            && *index == new_index
        {
            pos.sort = None;
            pos.page = 0;
            pos.scroll = [0; 2];
        }
        let mapping = match &self.remap {
            Some(PositionChange::Columns(index, mapping)) if *index == new_index => Some(mapping),
            Some(PositionChange::FormulaColumns(mappings)) => mappings.get(&new_index),
            _ => None,
        };
        if let Some(mapping) = mapping {
            pos.scroll[0] = 0;
            if let Some((column, descending)) = pos.sort {
                pos.sort = mapping
                    .get(column)
                    .copied()
                    .flatten()
                    .map(|i| (i, descending));
                if pos.sort.is_none() {
                    pos.page = 0;
                    pos.scroll = [0; 2];
                }
            }
        }
        pos.revision = super::position_revision(&self.replacement, new_index);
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
pub(super) fn parse<T: serde::de::DeserializeOwned>(yaml: &str) -> Result<T> {
    let mut options = serde_saphyr::Options::default();
    options.merge_keys = serde_saphyr::MergeKeyPolicy::Error;
    options.alias_limits.max_alias_expansions_per_anchor = 0;
    options.reject_unsupported_tags = true;
    serde_saphyr::from_str_with_options(yaml, options).map_err(err)
}
// Inspect structure only, including inactive views. Replacing an unrecognised
// filter must surface the old subtree before the user authorises the patch.
fn filter_fields(value: &Value, path: &str, depth: usize, out: &mut Vec<String>) {
    if depth > 20 {
        out.push(path.to_owned());
        return;
    }
    match value {
        Value::String(_) => {}
        Value::Null if depth == 0 => {}
        Value::Object(map) if map.len() == 1 => {
            let Some((op, items)) = map.iter().next() else {
                return;
            };
            let Some(items) = items.as_array().filter(|items| {
                matches!(op.as_str(), "and" | "or") || (op == "not" && items.len() == 1)
            }) else {
                out.push(format!("{path}.{op}"));
                return;
            };
            for (index, item) in items.iter().enumerate() {
                filter_fields(item, &format!("{path}.{op}[{index}]"), depth + 1, out);
            }
        }
        // A group with multiple operators is ambiguous as a whole.
        _ => out.push(path.to_owned()),
    }
}

pub(super) fn fields(root: &Value) -> Vec<String> {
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
    filter_fields(&root["filters"], "filters", 0, &mut out);
    if let Some(formulas) = root["formulas"].as_object() {
        for (name, value) in formulas {
            if !value.is_string() {
                out.push(format!("formulas.{name}"));
            }
        }
    }
    for (i, view) in root["views"].as_array().into_iter().flatten().enumerate() {
        if !matches!(
            view["type"].as_str(),
            Some("table" | "cards" | "list" | "kanban")
        ) {
            out.push(format!("views[{i}].type"));
        }
        filter_fields(
            &view["filters"],
            &format!("views[{i}].filters"),
            0,
            &mut out,
        );
    }
    out
}
#[derive(Clone, Copy)]
enum CreateView<'a> {
    Empty(&'a str),
    Duplicate(usize),
}

enum ViewLayout {
    Flow {
        begin: usize,
        end: usize,
    },
    Block {
        items: Vec<usize>,
        end: usize,
        indent: usize,
    },
}
fn view_layout(raw: &str) -> Result<ViewLayout> {
    let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let unsupported = "Не удалось определить границы списка views в YAML";
    let mut offset = 0;
    let mut start = None;
    for line in source.split_inclusive('\n') {
        if let Some((key, rest)) = line.split_once(':')
            && matches!(key.trim_end(), "views" | "\"views\"" | "'views'")
        {
            let rest = rest.trim();
            let tail = if rest.starts_with('[') && rest.contains('#') {
                patch::comment(rest)
                    .ok()
                    .and_then(|comment| rest.strip_suffix(comment))
                    .unwrap_or(rest)
                    .trim_end()
            } else {
                rest
            };
            if tail.starts_with('[') && tail.ends_with(']') {
                let pos = raw.len() - source.len()
                    + offset
                    + line.find(tail).ok_or(unsupported)?
                    + tail.len()
                    - 1;
                return Ok(ViewLayout::Flow {
                    begin: pos + 1 - tail.len(),
                    end: pos,
                });
            }
            if tail.is_empty() || tail.starts_with('#') {
                start = Some(offset + line.len());
                break;
            }
        }
        offset += line.len();
    }
    let start = start.ok_or(unsupported)?;
    let mut end = start;
    let mut indent = None;
    let mut items = Vec::new();
    for line in source[start..].split_inclusive('\n') {
        let body = line.trim_start_matches(' ');
        if body.trim().is_empty() || body.starts_with('#') {
            end += line.len();
            continue;
        }
        let spaces = line.len() - body.len();
        let item = body.starts_with("- ") || body.trim_end() == "-";
        if indent.is_none() {
            if !item {
                return Err(unsupported.into());
            }
            indent = Some(spaces);
        }
        if spaces < indent.unwrap() || (spaces == indent.unwrap() && !item) {
            break;
        }
        if item && Some(spaces) == indent {
            items.push(end);
        }
        end += line.len();
    }
    Ok(ViewLayout::Block {
        items,
        end,
        indent: indent.ok_or(unsupported)?,
    })
}

fn block_item(
    source: &str,
    items: &[usize],
    end: usize,
    index: usize,
) -> Result<std::ops::Range<usize>> {
    let unsupported = "Нет границ представления";
    let from = *items.get(index).ok_or(unsupported)?;
    let to = items.get(index + 1).copied().unwrap_or(end);
    // Keep comments inside the view, leave separators and comments for
    // the following sibling in their original location.
    let mut boundary = from;
    let mut offset = from;
    for line in source[from..to].split_inclusive('\n') {
        offset += line.len();
        if !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            boundary = offset;
        }
    }
    let item = source[from..boundary].trim_end_matches(['\r', '\n']);
    Ok(from..from + item.len())
}

// Insert at the end of the views sequence, leaving all existing bytes intact.
// The caller reparses the entire result and checks the exact semantic delta.
fn append_view(raw: &str, create: CreateView<'_>, name: &str, added: &Value) -> Result<String> {
    let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let nl = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let unsupported = "Не удалось определить границы представления";
    let (items, end, indent) = match view_layout(raw)? {
        ViewLayout::Flow { begin, end } => {
            let comma = if raw[begin..end].trim_end().ends_with(',') {
                " "
            } else {
                ", "
            };
            let mut out = raw.to_owned();
            out.insert_str(end, &format!("{comma}{added}"));
            return Ok(out);
        }
        ViewLayout::Block { items, end, indent } => (items, end, indent),
    };
    let pad = " ".repeat(indent);
    let quoted = serde_json::to_string(name).map_err(err)?;
    let mut row = match create {
        CreateView::Empty(kind) => format!(
            "{pad}- type: {kind}{nl}{pad}  name: {quoted}{nl}{pad}  order:{nl}{pad}    - file.name"
        ),
        CreateView::Duplicate(index) => {
            let range = block_item(source, &items, end, index)?;
            let from = range.start;
            let item = &source[range];
            if let Some((prefix, _, suffix)) = title_parts(source, index) {
                let first = prefix.len().checked_sub(from).ok_or(unsupported)?;
                let last = (source.len() - suffix.len())
                    .checked_sub(from)
                    .ok_or(unsupported)?;
                let token = item.get(first..last).ok_or(unsupported)?;
                if token.contains(['\n', '\r']) || token.starts_with(['&', '*', '!', '|', '>']) {
                    return Err(unsupported.into());
                }
                let mut row = item.to_owned();
                row.replace_range(first..last, &quoted);
                row
            } else {
                // Add a name to a temporary copy. Only the new sequence item
                // is appended, keeping the unnamed original byte-for-byte.
                let renamed = patch::patch(
                    "name",
                    source,
                    Some(index),
                    &Value::Null,
                    &Value::String(name.into()),
                )?;
                let ViewLayout::Block { items, end, .. } = view_layout(&renamed)? else {
                    return Err(unsupported.into());
                };
                let range = block_item(&renamed, &items, end, index)?;
                renamed[range].to_owned()
            }
        }
    };
    if source[..end].ends_with('\n') {
        row.push_str(nl)
    } else {
        row.insert_str(0, nl)
    }
    let mut out = raw.to_owned();
    out.insert_str(raw.len() - source.len() + end, &row);
    Ok(out)
}

fn title_parts(raw: &str, index: usize) -> Option<(&str, String, &str)> {
    let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let names: Names = parse(source).ok()?;
    let field = names.views.get(index)?.name.as_ref()?;
    let span = field.defined.span();
    let start = raw.len() - source.len() + span.byte_offset()? as usize;
    let end = start + span.byte_len()? as usize;
    if parse::<Value>(raw.get(start..end)?).ok()? != Value::String(field.value.clone()) {
        return None;
    }
    Some((raw.get(..start)?, field.value.clone(), raw.get(end..)?))
}

pub struct PreviousName {
    source: String,
    rev: String,
    index: usize,
}

impl Document {
    pub fn previous_name_request(&self) -> Option<PreviousName> {
        let (rev, index) = self.origin.as_ref()?;
        self.table.as_ref().ok()?;
        Some(PreviousName {
            source: self.source.clone(),
            rev: rev.clone(),
            index: *index,
        })
    }
}

impl PreviousName {
    pub fn plan(
        self,
        vault: &Vault,
        path: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<RenamePlan> {
        let name = vault
            .find_previous_base_name(path, self.index, &self.source, &cancelled)?
            .ok_or("Нет подходящего снимка для этого представления")?;
        if cancelled() || vault.base_changed(path, &self.rev) {
            return Err("Поиск отменён или база изменилась".into());
        }
        vault.plan_named_view(path, &self.source, &self.rev, self.index, &name, None)
    }
}

impl Vault {
    /// Only offer a title. The caller must still prepare and review a fresh rename.
    pub fn previous_base_name(
        &self,
        path: &str,
        index: usize,
        current: &str,
    ) -> Result<Option<String>> {
        self.find_previous_base_name(path, index, current, || false)
    }

    fn find_previous_base_name(
        &self,
        path: &str,
        index: usize,
        current: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<String>> {
        use std::fs;
        if !self.is_base(path) || !self.snapshots_enabled() {
            return Ok(None);
        }
        let dir = self.state_dir("base-history", &self.checked_entry(path)?)?;
        let Some((before, name, after)) = title_parts(current, index) else {
            return Ok(None);
        };
        let mut files = Vec::new();
        for (origin, dir) in self.document_archives(path, "base-history", dir, &cancelled)? {
            if !dir.try_exists().map_err(err)? {
                continue;
            }
            files.extend(
                fs::read_dir(&dir)
                    .map_err(err)?
                    .take_while(|_| !cancelled())
                    .flatten()
                    .filter_map(|e| {
                        let p = e.path();
                        if p.extension()? != "base" || !e.file_type().ok()?.is_file() {
                            return None;
                        }
                        Some((e.metadata().ok()?.modified().ok()?, p, origin.clone()))
                    }),
            );
        }
        if cancelled() {
            return Err("Поиск отменён".into());
        }
        files.sort_unstable_by(|a, b| b.cmp(a));
        let mut budget = 16 * 1024 * 1024;
        for (_, file, origin) in files.into_iter().take(64) {
            if cancelled() {
                return Err("Поиск отменён".into());
            }
            if budget < 1_048_577 {
                break;
            }
            if file.canonicalize().ok().as_ref() != Some(&file) {
                continue;
            }
            let Ok((raw, _pin)) = crate::access::read_pinned(&file, 1_048_576) else {
                continue;
            };
            budget -= raw.len();
            if !file
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&format!("{}-", self.revision(&origin, &raw))))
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
        self.plan_view_change(path, doc, name, None)
    }

    pub fn plan_base_add_view(
        &self,
        path: &str,
        doc: &Document,
        name: &str,
        kind: &str,
    ) -> Result<RenamePlan> {
        if !matches!(kind, "table" | "list" | "cards" | "kanban") {
            return Err("Неизвестный тип представления".into());
        }
        self.plan_view_change(path, doc, name, Some(CreateView::Empty(kind)))
    }

    pub fn plan_base_duplicate_view(
        &self,
        path: &str,
        doc: &Document,
        name: &str,
    ) -> Result<RenamePlan> {
        let (_, index) = doc.origin.as_ref().ok_or("Нужен файл базы")?;
        self.plan_view_change(path, doc, name, Some(CreateView::Duplicate(*index)))
    }

    fn plan_view_change(
        &self,
        path: &str,
        doc: &Document,
        name: &str,
        create: Option<CreateView<'_>>,
    ) -> Result<RenamePlan> {
        let (rev, index) = doc.origin.as_ref().ok_or("Нужен файл базы")?;
        if doc.table.is_err() {
            return Err("Выберите поддерживаемое представление".into());
        }
        self.plan_named_view(path, &doc.source, rev, *index, name, create)
    }

    fn plan_named_view(
        &self,
        path: &str,
        raw: &str,
        rev: &str,
        index: usize,
        name: &str,
        create: Option<CreateView<'_>>,
    ) -> Result<RenamePlan> {
        if !self.is_base(path) || self.revision(path, raw.as_bytes()) != rev {
            return Err("Обновите базу и выберите поддерживаемое представление".into());
        }
        Self::named_view_update(path, raw, rev, index, name, create)
    }

    pub fn plan_embedded_add_view(
        &self,
        path: &str,
        doc: &Document,
        index: usize,
        name: &str,
        kind: Option<&str>,
        route: &[(String, String)],
    ) -> Result<EmbeddedEdit> {
        if doc.table.is_err()
            || doc.revision != super::position_revision(&doc.source, index)
            || index >= doc.views.len()
            || doc.origin.as_ref().is_some_and(|(_, i)| *i != index)
        {
            return Err("Обновите представление базы".into());
        }
        let create = match kind {
            Some(kind @ ("table" | "list" | "cards" | "kanban")) => CreateView::Empty(kind),
            Some(_) => return Err("Неизвестный тип представления".into()),
            None => CreateView::Duplicate(index),
        };
        self.plan_embedded_definition(path, doc, route, |target, rev| {
            let mut plan =
                Self::named_view_update(target, &doc.source, rev, index, name, Some(create))?;
            plan.old = format!("Представлений · {}", doc.views.len());
            let description = match create {
                CreateView::Empty("table") => "Таблица".into(),
                CreateView::Empty("list") => "Список".into(),
                CreateView::Empty("kanban") => "Канбан".into(),
                CreateView::Empty(_) => "Карточки".into(),
                CreateView::Duplicate(i) => {
                    format!("Копия представления {} · {}", i + 1, doc.views[i])
                }
            };
            plan.new = format!("{} · {} · {description}", doc.views.len() + 1, plan.new);
            plan.remap = Some(PositionChange::Added);
            Ok(plan)
        })
    }

    fn named_view_update(
        path: &str,
        raw: &str,
        rev: &str,
        index: usize,
        name: &str,
        create: Option<CreateView<'_>>,
    ) -> Result<RenamePlan> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 128 || name.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{2028}'|'\u{2029}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        }) {
            return Err("Укажите имя до 128 символов в одну строку".into());
        }
        let normalized = raw.replace("\r\n", "\n");
        if normalized.contains(['\0', '\r'])
            || (raw.contains("\r\n") && raw.matches('\n').count() != raw.matches("\r\n").count())
        {
            return Err("Для записи нужны UTF-8 и единые окончания строк".into());
        }
        let source = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut expected: Value = parse(source)?;
        let names: Names = parse(source)?;
        if let Some(create) = create {
            if names.views.len() >= 128 {
                return Err("В базе уже 128 представлений".into());
            }
            if names
                .views
                .iter()
                .filter_map(|v| v.name.as_ref())
                .any(|n| n.value.trim().to_lowercase() == name.to_lowercase())
            {
                return Err("Нужно новое уникальное имя".into());
            }
            let added = match create {
                CreateView::Empty(kind) => {
                    serde_json::json!({"type":kind, "name":name, "order":["file.name"]})
                }
                CreateView::Duplicate(i) => {
                    let mut view = expected["views"][i].clone();
                    let object = view
                        .as_object_mut()
                        .ok_or("Нет представления для копирования")?;
                    object.insert("name".into(), name.into());
                    view
                }
            };
            expected["views"]
                .as_array_mut()
                .ok_or("Нужен список views")?
                .push(added.clone());
            let extra = fields(&expected);
            let replacement = append_view(raw, create, name, &added)?;
            if replacement.len() > 1_048_576
                || parse::<Value>(replacement.trim_start_matches('\u{feff}'))? != expected
            {
                return Err(
                    "Не удалось добавить представление без изменения остальных полей".into(),
                );
            }
            return Ok(RenamePlan {
                remap: None,
                path: path.into(),
                rev: rev.to_owned(),
                original: raw.to_owned(),
                old: String::new(),
                new: name.into(),
                replacement,
                extra,
            });
        }
        if names.views.get(index).is_some_and(|v| v.name.is_none()) {
            let unsupported = "Нельзя однозначно добавить имя в этом YAML";
            let view = &expected["views"][index];
            if !view.is_object() || view.get("name").is_some() {
                return Err(unsupported.into());
            }
            if names
                .views
                .iter()
                .filter_map(|v| v.name.as_ref())
                .any(|n| n.value.trim().to_lowercase() == name.to_lowercase())
            {
                return Err("Нужно новое уникальное имя".into());
            }
            let next = Value::String(name.into());
            let changed = match view_layout(source)? {
                ViewLayout::Block { .. } => {
                    patch::patch("name", source, Some(index), &Value::Null, &next)?
                }
                ViewLayout::Flow { begin, end } => {
                    let items = reorder::flow_items(source, begin, end)?;
                    if items.len() != names.views.len() {
                        return Err(unsupported.into());
                    }
                    let mut out = source.to_owned();
                    out.insert_str(items[index].start + 1, &format!("\"name\": {next}, "));
                    out
                }
            };
            expected["views"][index]["name"] = next;
            let replacement = format!("{}{}", &raw[..raw.len() - source.len()], changed);
            if replacement.len() > 1_048_576 || parse::<Value>(&changed)? != expected {
                return Err(unsupported.into());
            }
            return Ok(RenamePlan {
                remap: Some(PositionChange::AssignedName),
                path: path.into(),
                rev: rev.to_owned(),
                original: raw.to_owned(),
                old: format!("{} · Без названия", index + 1),
                new: name.into(),
                replacement,
                extra: fields(&expected),
            });
        }
        let field = names
            .views
            .get(index)
            .and_then(|v| v.name.as_ref())
            .ok_or("Нет имени представления")?;
        if names
            .views
            .iter()
            .filter_map(|v| v.name.as_ref())
            .any(|n| n.value.to_lowercase() == name.to_lowercase() && n.value != field.value)
            || names
                .views
                .iter()
                .filter(|v| v.name.as_ref().is_some_and(|n| n.value == field.value))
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
            || expected["views"][index]["name"] != field.value
        {
            return Err(unsupported.into());
        }
        let extra = fields(&expected);
        expected["views"][index]["name"] = name.into();
        let mut replacement = raw.to_owned();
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
            remap: Some(PositionChange::Rename),
            path: path.into(),
            rev: rev.to_owned(),
            original: raw.to_owned(),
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
            if plan.restored_source().is_some() {
                crate::DocumentKind::RestoreBase
            } else {
                crate::DocumentKind::Base
            },
            |current| {
                if let Some(PositionChange::Restore(snapshot, _)) = &plan.remap
                    && (current != plan.original
                        || self.read_base_snapshot(&plan.path, snapshot)? != plan.replacement)
                {
                    return Err("Версия изменилась. Откройте историю заново".into());
                }
                Ok(plan.replacement.clone())
            },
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
