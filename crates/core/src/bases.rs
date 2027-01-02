//! Read-only query evaluation. Definition changes require a reviewed YAML patch.
use super::{Result, Vault, err, properties, tags};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, io::Read};
mod clipboard;
mod display;
pub(crate) use clipboard::write_spreadsheet_cell;
pub use clipboard::{CsvExport, CsvSeparator};
pub use display::{CellFormat, SavedDisplay};
mod folds;
mod group_choices;
mod item;
mod kanban;
pub use folds::FoldSnapshot;
pub use group_choices::GroupChoices;
pub use kanban::{KanbanCard, KanbanMove, lane_edit};
mod expr;
mod suggestions;
pub use suggestions::Suggestion;
mod watch;
pub use watch::{RowWatch, RowWrites};
mod backlinks;
mod computed;
mod html;
pub use html::{HtmlRun, HtmlStyle};
mod dependencies;
mod property_usage;
pub use property_usage::PropertyUsage;
mod cell;
mod frontmatter;
pub use cell::{
    CellDraft, CellRequest, PasteArea, RangeHistory, RangeMode, RangeOutcome, RangePlan,
};
mod links;
mod outgoing;
mod rename;
pub use links::{RestoreLinks, ViewLinkHit, ViewLinks, view_fragment};
pub use rename::{
    Appearance, BaseLinkCheck, BaseSnapshot, Columns, EmbeddedEdit, FilterPreview, Filters,
    FormulaCatalog, FormulaChange, FormulaInfo, Grouping, PreviousName, RenamePlan, ViewChange,
};
mod embed;
mod scalar;
mod temporal;
use scalar::Scalar;
mod diagnostics;
mod views;
pub use diagnostics::{ViewInfo, ViewIssue};
pub use embed::{Embed, EmbedPreview, LiveBase, LiveQuery, TabRequest, live_bases, live_blocks};
use expr::{Expr, Plan};
pub use views::{Cover, Marker, Presentation};

pub const PAGE_SIZE: usize = 80;

/// Local workspace state only. The definition and view must still describe
/// the same columns before a saved column index can be used again.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Position {
    revision: String,
    pub sort: Option<(usize, bool)>,
    pub page: u16,
    pub scroll: [u16; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folds: Option<FoldSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<SavedRange>,
}

/// The layout never contains cell values or note paths. A sort change, an
/// inserted row, or folding a group must not retarget a restored selection.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedRange {
    pub anchor: (usize, usize),
    pub head: (usize, usize),
    pub cursor: (usize, usize),
    identity: String,
}

impl SavedRange {
    fn valid(&self) -> bool {
        let ((a, b), (c, d), (r, k)) = (self.anchor, self.head, self.cursor);
        self.identity.len() == 64
            && self.identity.bytes().all(|b| b.is_ascii_hexdigit())
            && (a.min(c)..=a.max(c)).contains(&r)
            && (b.min(d)..=b.max(d)).contains(&k)
    }

    pub fn capture(
        table: &Table,
        anchor: (usize, usize),
        head: (usize, usize),
        cursor: (usize, usize),
        visible: impl Fn(usize) -> bool,
    ) -> Option<Self> {
        if table.presentation != Presentation::Table
            || table.random_sample.is_some()
            || [anchor, head, cursor]
                .into_iter()
                .any(|(r, c)| r >= table.rows.len() || c >= table.headers.len() || !visible(r))
        {
            return None;
        }
        let mut hash = blake3::Hasher::new();
        for col in anchor.1.min(head.1)..=anchor.1.max(head.1) {
            let key = table.column_key(col)?;
            hash.update(&(key.len() as u64).to_le_bytes());
            hash.update(key.as_bytes());
        }
        for (i, row) in table
            .rows
            .iter()
            .enumerate()
            .take(anchor.0.max(head.0) + 1)
            .skip(anchor.0.min(head.0))
        {
            if visible(i) {
                let path = &row.path;
                hash.update(&(i as u64).to_le_bytes());
                hash.update(&(path.len() as u64).to_le_bytes());
                hash.update(path.as_bytes());
            }
        }
        let range = Self {
            anchor,
            head,
            cursor,
            identity: hash.finalize().to_hex().to_string(),
        };
        range.valid().then_some(range)
    }
}
fn position_revision(source: &str, index: usize) -> String {
    let mut revision = blake3::Hasher::new();
    revision.update(&(index as u64).to_le_bytes());
    revision.update(source.as_bytes());
    revision.finalize().to_hex().to_string()
}
impl Position {
    pub(crate) fn valid(&self) -> bool {
        self.revision.len() == 64
            && self.revision.bytes().all(|c| c.is_ascii_hexdigit())
            && self.sort.is_none_or(|(i, _)| i < 64)
            && self.folds.as_ref().is_none_or(FoldSnapshot::valid)
            && self.selection.as_ref().is_none_or(SavedRange::valid)
    }
}
pub struct Document {
    pub rows_watch: std::sync::Arc<RowWatch>,
    origin: Option<(String, usize)>,
    revision: String,
    pub source: String,
    pub views: Vec<String>,
    view_info: Vec<ViewInfo>,
    unique_name: Option<String>,
    display_revision: String,
    pub table: Result<Table>,
}
pub fn valid_saved_name(name: &str) -> bool {
    name.len() <= 1024 && !name.trim().is_empty() && !name.chars().any(char::is_control)
}
impl Document {
    pub fn view_catalog(&self) -> &[ViewInfo] {
        &self.view_info
    }

    /// Literal type from YAML, including types the renderer cannot load.
    pub fn view_kind(&self, index: usize) -> Option<&str> {
        self.view_info.get(index)?.kind.as_deref()
    }

    /// Structural checks only. The active table may have a separate query error.
    pub fn view_issue(&self, index: usize) -> Option<&ViewIssue> {
        self.view_info.get(index)?.issue.as_ref()
    }

    /// Only identifies the renderer. Invalid options can still prevent loading.
    pub fn supported_view_kind(&self, index: usize) -> bool {
        matches!(
            self.view_kind(index),
            Some("table" | "list" | "cards" | "kanban")
        )
    }

    pub fn link_name(&self) -> Option<&str> {
        self.origin.as_ref()?;
        self.unique_name
            .as_deref()
            .filter(|n| crate::link_format::valid_view_name(n))
    }
    /// Layout identity is a literal YAML name, never a link fragment.
    pub fn saved_view_name(&self) -> Option<&str> {
        self.origin.as_ref()?;
        self.unique_name.as_deref().filter(|n| valid_saved_name(n))
    }
    pub fn file_revision(&self) -> Option<&str> {
        self.origin.as_ref().map(|(r, _)| r.as_str())
    }
    pub fn position(
        &self,
        sort: Option<(usize, bool)>,
        offset: usize,
        scroll: [u16; 2],
    ) -> Option<Position> {
        self.position_with_folds(sort, offset, scroll, None)
    }
    pub fn position_with_folds(
        &self,
        sort: Option<(usize, bool)>,
        offset: usize,
        scroll: [u16; 2],
        folds: Option<FoldSnapshot>,
    ) -> Option<Position> {
        self.position_with_range(sort, offset, scroll, folds, None)
    }
    pub fn position_with_range(
        &self,
        sort: Option<(usize, bool)>,
        offset: usize,
        scroll: [u16; 2],
        folds: Option<FoldSnapshot>,
        selection: Option<SavedRange>,
    ) -> Option<Position> {
        self.table.as_ref().ok()?;
        let folds = folds.filter(FoldSnapshot::valid);
        if sort.is_none()
            && offset == 0
            && scroll == [0; 2]
            && folds.is_none()
            && selection.is_none()
        {
            return None;
        }
        Some(Position {
            revision: self.revision.clone(),
            sort,
            page: (offset / PAGE_SIZE).try_into().ok()?,
            scroll,
            folds,
            selection,
        })
    }
    pub fn restore_position(&mut self, saved: Option<Position>) -> Option<Position> {
        let mut saved = saved.filter(|p| p.revision == self.revision && p.valid())?;
        let table = self.table.as_mut().ok()?;
        if let Some((column, desc)) = saved.sort {
            if column >= table.headers.len() || table.presentation != Presentation::Table {
                return None;
            }
            table.sort(Some(column), desc);
        }
        let last = table.rows.len().saturating_sub(1) / PAGE_SIZE;
        if usize::from(saved.page) > last {
            saved.page = last as u16;
            saved.scroll = [0; 2];
        }
        Some(saved)
    }
}
#[derive(Debug)]
pub struct Table {
    /// Identity of a volatile result, never serialized into the definition or workspace.
    pub random_sample: Option<String>,
    pub presentation: Presentation,
    pub kanban: bool,
    pub summaries: BTreeMap<usize, Vec<String>>,
    // The title may contain the same separator as the rendered value.
    // Keep the exact name and whether it is a user-defined expression.
    summary_rules: Vec<Option<(String, bool)>>,
    group_column: Option<usize>,
    keys: Vec<String>,
    pub headers: Vec<String>,
    pub widths: Vec<f32>,
    pub rows: Vec<Row>,
    pub skipped: usize,
    pub incomplete_backlinks: usize,
    pub incomplete_yaml: usize,
    group_property: Option<String>,
    pub group_label: Option<String>,
    pub group_choices: GroupChoices,
    empty_groups: Vec<group_choices::EmptyGroup>,
    groups: folds::Groups,
    descending: bool,
    directions: Vec<bool>,
}
#[derive(Clone, Debug, serde::Serialize)]
pub struct CellLink {
    pub web: bool,
    pub available: bool,
    pub path: String,
    pub fragment: String,
    pub label: String,
}
/// UTF-8 byte range in the displayed cell, excluding any list separators.
#[derive(Clone, Debug, serde::Serialize)]
pub struct CellIcon {
    pub start: usize,
    pub end: usize,
    pub name: &'static str,
}

#[derive(Debug)]
pub struct Row {
    group_choice: usize,
    saved_order: usize,
    // Snapshot the parsed YAML keys, including explicit nulls. The display
    // string alone cannot distinguish absent keys from empty values.
    property_presence: Box<[Option<bool>]>,
    summary_values: Box<[Value]>,
    pub path: String,
    pub cells: Vec<String>,
    pub link_cells: BTreeMap<usize, Vec<CellLink>>,
    pub image_cells: BTreeMap<usize, Vec<String>>,
    pub icon_cells: BTreeMap<usize, Vec<CellIcon>>,
    pub html_cells: BTreeMap<usize, Vec<HtmlRun>>,
    scalars: Vec<Scalar>,
    pub group: Option<String>,
    pub group_icons: Vec<CellIcon>,
    pub group_html: Vec<HtmlRun>,
    group_key: Scalar,
    group_slot: usize,
    group_identity: Option<[u8; 16]>,
    rank: Option<usize>,
    checks: Vec<Option<bool>>,
    pub cover: Option<Cover>,
    sort_keys: Vec<(String, Scalar, usize)>,
    structured_order: Box<[(usize, expr::order::StructuredOrder)]>,
}
impl Row {
    /// Portable row data for CLI and desktop MCP. View-local overrides are
    /// added by the desktop after this record has been constructed.
    pub fn query_record(&self, index: usize) -> Value {
        use serde_json::json;
        let cover = match &self.cover {
            Some(Cover::Image(path)) => json!({"kind":"image","path":path}),
            Some(Cover::Color(color)) => json!({"kind":"color","color":format!("#{color:06x}")}),
            Some(Cover::Remote(url)) => json!({"kind":"remote","url":url}),
            Some(Cover::Unavailable) => json!({"kind":"unavailable"}),
            None => Value::Null,
        };
        json!({
            "index":index, "path":self.path, "group":self.group, "cells":self.cells,
            "propertyPresent":(0..self.cells.len()).map(|col| self.property_present(col)).collect::<Vec<_>>(),
            "cellLinks":self.link_cells, "imageCells":self.image_cells,
            "iconCells":self.icon_cells, "htmlCells":self.html_cells,
            "groupIcons":self.group_icons, "groupHtml":self.group_html,
            "cover":cover,
        })
    }

    /// Numeric value before display formatting. Never coerce dates or text.
    pub fn cell_number(&self, column: usize) -> Option<f64> {
        self.scalars.get(column).copied()?.number()
    }

    /// None for a non-note row or a computed, file or context column.
    pub fn property_present(&self, column: usize) -> Option<bool> {
        self.property_presence.get(column).copied().flatten()
    }

    pub fn checkbox(&self, column: usize) -> Option<bool> {
        self.checks.get(column).copied().flatten()
    }
    fn structured_key(&self, index: usize) -> Option<&expr::order::StructuredOrder> {
        let i = self
            .structured_order
            .binary_search_by_key(&index, |entry| entry.0)
            .ok()?;
        Some(&self.structured_order[i].1)
    }

    fn compare_column(
        &self,
        other: &Self,
        index: usize,
        a: (Scalar, &str),
        b: (Scalar, &str),
    ) -> std::cmp::Ordering {
        match (self.structured_key(index), other.structured_key(index)) {
            (Some(x), Some(y)) => x.cmp(y),
            (Some(_), None) => std::cmp::Ordering::Greater,
            (None, Some(_)) => std::cmp::Ordering::Less,
            (None, None) => a.0.compare(a.1, b.0, b.1),
        }
    }

    fn compare_group(&self, other: &Self) -> std::cmp::Ordering {
        if self.group.is_none() && other.group.is_none() {
            return std::cmp::Ordering::Equal;
        }
        // Compare list elements and object fields before the rendered label. Distinct groups
        // can share the same caption, and aliases can hide numeric order.
        self.structured_key(self.group_slot)
            .cmp(&other.structured_key(other.group_slot))
            .then_with(|| {
                self.group_key.compare(
                    self.group.as_deref().unwrap_or_default(),
                    other.group_key,
                    other.group.as_deref().unwrap_or_default(),
                )
            })
            .then_with(|| self.group_identity.cmp(&other.group_identity))
    }

    pub fn same_group(&self, other: &Self) -> bool {
        self.rank == other.rank && self.compare_group(other).is_eq()
    }
}
fn property_name(key: &str) -> Option<&str> {
    if key.starts_with("file.") || key.starts_with("formula.") || key.starts_with("this.") {
        return None;
    }
    Some(key.strip_prefix("note.").unwrap_or(key)).filter(|name| !name.is_empty())
}

impl Table {
    /// Read-only metadata. Editing still requires the narrower note_key checks.
    pub fn property_name(&self, column: usize) -> Option<&str> {
        property_name(self.column_key(column)?)
    }

    /// Sorting always compares group rank and typed group key before columns.
    /// The range therefore includes the whole group even across page boundaries.
    pub fn group_range(&self, index: usize) -> Option<std::ops::Range<usize>> {
        self.groups.range(index, self.rows.len())
    }

    pub fn column_key(&self, index: usize) -> Option<&str> {
        self.keys.get(index).map(String::as_str)
    }
    pub fn restore_saved_order(&mut self) {
        self.rows.sort_unstable_by_key(|row| row.saved_order);
    }
    pub fn sort(&mut self, column: Option<usize>, desc: bool) {
        let column = column.filter(|&k| k < self.headers.len());
        self.rows.sort_by(|a, b| {
            let rank = a.rank.cmp(&b.rank);
            if !rank.is_eq() {
                return rank;
            }
            let group = a.compare_group(b);
            if !group.is_eq() {
                return if self.descending {
                    group.reverse()
                } else {
                    group
                };
            }
            let Some(k) = column else {
                for ((x, y), desc) in a.sort_keys.iter().zip(&b.sort_keys).zip(&self.directions) {
                    let cmp = a.compare_column(b, x.2, (x.1, &x.0), (y.1, &y.0));
                    if !cmp.is_eq() {
                        return if *desc { cmp.reverse() } else { cmp };
                    }
                }
                return group;
            };
            let order = a.compare_column(
                b,
                k,
                (a.scalars[k], &a.cells[k]),
                (b.scalars[k], &b.cells[k]),
            );
            if desc { order.reverse() } else { order }
        })
    }
}
#[derive(Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
enum Direction {
    #[default]
    Asc,
    Desc,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    property: String,
    #[serde(default)]
    direction: Direction,
}
#[derive(Deserialize)]
struct Definition {
    #[serde(default)]
    summaries: BTreeMap<String, Value>,
    #[serde(default)]
    formulas: BTreeMap<String, Value>,
    #[serde(default)]
    filters: Value,
    #[serde(default)]
    properties: BTreeMap<String, Value>,
    views: Vec<Value>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    filters: Value,
    #[serde(default)]
    order: Vec<String>,
    limit: Option<usize>,
    #[serde(rename = "groupBy")]
    group_by: Option<Group>,
    #[serde(rename = "groupOrder")]
    group_order: Option<Vec<Value>>,
    #[serde(default)]
    sort: Vec<Group>,
    #[serde(default)]
    summaries: BTreeMap<String, String>,
    #[serde(rename = "cardSize")]
    card_size: Option<f32>,
    #[serde(rename = "imageAspectRatio")]
    image_aspect_ratio: Option<f32>,
    #[serde(default, rename = "imageFit")]
    image_fit: String,
    image: Option<String>,
    #[serde(default)]
    markers: String,
    #[serde(rename = "indentProperties")]
    indent_properties: Option<bool>,
    separator: Option<String>,
    #[serde(default, alias = "columnSize")]
    column_size: Value,
}
/// Check a proposed inline definition without evaluating formulas or opening files.
/// Keep the original YAML intact. Extension fields require a separate review.
pub(crate) fn check_inline_source(source: &str) -> Result<()> {
    if source.len() > 1_048_576 {
        return Err("Описание базы больше 1 МиБ".into());
    }
    let raw: Value = rename::parse(source)?;
    let fields = rename::fields(&raw);
    if let Some(first) = fields.first() {
        return Err(format!("Проверьте неизвестные поля базы · {first}"));
    }
    let definition: Definition = serde_json::from_value(raw).map_err(err)?;
    if !(1..=128).contains(&definition.views.len()) {
        return Err("В базе нужно от 1 до 128 представлений".into());
    }
    for value in definition.views {
        let view: View = serde_json::from_value(value).map_err(err)?;
        view.presentation()?;
        views::ranks(&view)?;
    }
    Ok(())
}

pub(crate) const TABLE_TEMPLATE: &str =
    "views:\n  - type: table\n    name: Таблица\n    order:\n      - file.name\n";

fn label(key: &str) -> &str {
    match key {
        "file.name" => "Имя",
        "file.properties" => "Свойства",
        "file.folder" => "Папка",
        "file.size" => "Размер",
        "file.ctime" => "Создано",
        "file.mtime" => "Изменено",
        "file.tags" => "Теги",
        "file.links" => "Исходящие ссылки",
        "file.backlinks" => "Обратные ссылки",
        "file.ext" => "Расширение",
        "file.path" => "Путь",
        "file.basename" => "Имя без расширения",
        other => other
            .strip_prefix("note.")
            .or_else(|| other.strip_prefix("formula."))
            .unwrap_or(other),
    }
}
struct File<'a> {
    vault: &'a Vault,
    links: outgoing::Links,
    incoming: &'a [&'a str],
    path: &'a str,
    folder: &'a str,
    name: &'a str,
    stem: &'a str,
    ext: &'a str,
    props: BTreeMap<String, Value>,
    incomplete_yaml: bool,
    stamp: Option<crate::index::Stamp>,
    tags: Vec<String>,
    tag_keys: std::collections::BTreeSet<String>,
}
impl<'a> File<'a> {
    fn new(path: &'a str, vault: &'a Vault) -> Self {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("/", path));
        let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
        Self {
            vault,
            links: Default::default(),
            incoming: &[],
            path,
            folder,
            name,
            stem,
            ext,
            props: Default::default(),
            incomplete_yaml: false,
            stamp: None,
            tags: vec![],
            tag_keys: Default::default(),
        }
    }
    fn source(path: &str, v: &Vault, full: bool) -> Result<String> {
        let mut raw = String::new();
        let mut reader = v.open_indexed_input(path)?.take(4_194_305);
        if full {
            reader.read_to_string(&mut raw).map_err(err)?;
        } else {
            use std::io::{BufRead, BufReader};
            let mut reader = BufReader::new(reader);
            loop {
                let start = raw.len();
                if reader.read_line(&mut raw).map_err(err)? == 0 {
                    break;
                }
                let line = raw[start..].trim_end_matches(['\n', '\r']);
                if start == 0 {
                    if line.trim_start_matches('\u{feff}') != "---" {
                        return Ok(String::new());
                    }
                } else if matches!(line, "---" | "...") {
                    break;
                }
            }
        }
        if raw.len() > 4_194_304 {
            return Err("Большой файл".into());
        }
        Ok(raw)
    }
    fn parse(&mut self, raw: &str, scan_tags: bool, scan_links: bool) -> Result<()> {
        let text = raw.trim_start_matches('\u{feff}');
        if scan_tags {
            for tag in tags::occurrences(text) {
                if self.tag_keys.insert(tag.name.to_lowercase()) {
                    self.tags.push(format!("#{}", tag.name));
                }
            }
        }
        let Ok(fields) = properties::fields(text) else {
            return self.read_nested(text, scan_links);
        };
        if fields.iter().any(|f| f.key == "$address") && fields.iter().any(|f| f.key == "$split") {
            return self.read_nested(text, scan_links);
        }
        if scan_links {
            self.collect_links(text, &fields)?;
        }
        for field in fields {
            let mut values = field
                .values
                .into_iter()
                .map(|p| match p.kind {
                    properties::Kind::Boolean | properties::Kind::Number => {
                        serde_json::from_str(&p.text).unwrap_or(Value::String(p.text))
                    }
                    properties::Kind::Date | properties::Kind::DateTime => {
                        temporal::parse(&p.text).unwrap_or(Value::String(p.text))
                    }
                    _ => Value::String(p.text),
                })
                .collect::<Vec<_>>();
            let value = if field.list {
                Value::Array(values)
            } else {
                values.pop().unwrap_or_default()
            };
            self.props.insert(field.key, value);
        }
        Ok(())
    }
    fn note_value(&self, key: &str) -> Option<&Value> {
        // Preserve the meaning of literal dotted keys. Such keys are never
        // accepted by the lossless property editor.
        if let Some(value) = self.props.get(key) {
            return Some(value);
        }
        let mut parts = key.split('.');
        let mut value = self.props.get(parts.next()?)?;
        for part in parts {
            if part.is_empty() || temporal::kind(value).is_some() {
                return None;
            }
            value = value.as_object()?.get(part)?;
        }
        Some(value)
    }

    fn value(&self, k: &str) -> Value {
        match k {
            "file.properties" => Value::Object(self.props.clone().into_iter().collect()),
            "file.name" => self.name.into(),
            "file.ctime" => temporal::metadata(self.stamp.and_then(|m| m.created)),
            "file.mtime" => temporal::metadata(self.stamp.map(|m| m.modified)),
            "file.size" => self.stamp.map(|m| Value::from(m.size)).unwrap_or_default(),
            "file.basename" => self.stem.into(),
            "file.path" => self.path.into(),
            "file.folder" => self.folder.into(),
            "file.ext" => self.ext.into(),
            "file.links" => self.links.value(),
            "file.backlinks" => Value::Array(
                self.incoming
                    .iter()
                    .map(|p| computed::indexed(p, ""))
                    .collect(),
            ),
            "file.tags" => Value::Array(self.tags.iter().cloned().map(Value::String).collect()),
            _ => self
                .note_value(k.strip_prefix("note.").unwrap_or(k))
                .cloned()
                .unwrap_or_default(),
        }
    }
    fn display(&self, k: &str, val: Value) -> String {
        self.display_parts(k, val, &mut Vec::new(), &mut Vec::new())
    }

    fn display_parts(
        &self,
        k: &str,
        val: Value,
        icons: &mut Vec<CellIcon>,
        html_runs: &mut Vec<HtmlRun>,
    ) -> String {
        fn append(
            v: Value,
            text: &mut String,
            icons: &mut Vec<CellIcon>,
            html_runs: &mut Vec<HtmlRun>,
        ) {
            match v {
                Value::Null => {}
                Value::String(t) => text.push_str(&t),
                Value::Array(a) => {
                    for (i, item) in a.into_iter().enumerate() {
                        if i > 0 {
                            text.push_str(", ");
                        }
                        append(item, text, icons, html_runs);
                    }
                }
                other => {
                    if let Some(icon) = computed::icon_name(&other)
                        .and_then(crate::theme_colors::LucideIcon::from_name)
                    {
                        let start = text.len();
                        text.push_str(icon.name());
                        icons.push(CellIcon {
                            start,
                            end: text.len(),
                            name: icon.name(),
                        });
                    } else if let Some(label) = html::text(&other) {
                        let offset = text.len();
                        text.push_str(label);
                        if let Some(runs) = other.get("runs").and_then(Value::as_array) {
                            let mut end = 0;
                            for raw in runs {
                                let Ok(mut run) = HtmlRun::deserialize(raw) else {
                                    continue;
                                };
                                if run.start < end || label.get(run.start..run.end).is_none() {
                                    continue;
                                }
                                end = run.end;
                                run.start += offset;
                                run.end += offset;
                                html_runs.push(run);
                            }
                        }
                    } else if let Some(label) = computed::display(&other) {
                        text.push_str(label);
                    } else {
                        text.push_str(
                            &temporal::display(&other)
                                .unwrap_or_else(|| temporal::json_text(&other)),
                        );
                    }
                }
            }
        }
        if k == "file.name" && self.ext.eq_ignore_ascii_case("md") {
            return self.stem.into();
        }
        let mut text = String::new();
        append(val, &mut text, icons, html_runs);
        text
    }
}

impl Vault {
    pub fn set_base_language(&self, language: crate::UiLanguage) {
        self.base_english.store(
            language == crate::UiLanguage::En,
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    pub(crate) fn base_language(&self) -> crate::UiLanguage {
        if self.base_english.load(std::sync::atomic::Ordering::Relaxed) {
            crate::UiLanguage::En
        } else {
            crate::UiLanguage::Ru
        }
    }

    pub fn is_base(&self, p: &str) -> bool {
        self.bases.contains(p)
    }
    pub fn base_target(&self, from: &str, link: &str) -> Option<Result<String>> {
        let name = crate::references::path_part(link).trim();
        if !percent_encoding::percent_decode_str(name)
            .decode_utf8()
            .ok()?
            .to_ascii_lowercase()
            .ends_with(".base")
        {
            return None;
        }
        self.attachment_target(from, name)
    }
    pub fn base(&self, path: &str, index: usize, cancelled: impl Fn() -> bool) -> Result<Document> {
        self.base_selected(path, index, None, cancelled)
            .map(|(_, doc)| doc)
    }
    pub fn base_selected(
        &self,
        path: &str,
        index: usize,
        name: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Result<(usize, Document)> {
        self.base_in(path, index, name, path, cancelled)
    }
    pub(crate) fn read_definition(&self, path: &str) -> Result<String> {
        if !self.is_base(path) {
            return Err("База не найдена".into());
        }
        let bytes = self.structured_bytes(path, 1_048_576, "Описание базы больше 1 МиБ")?;
        String::from_utf8(bytes).map_err(err)
    }
    /// Identify reviewed YAML for a guarded preview without reopening a file
    /// that another editor could already have replaced.
    pub fn base_source_revision(&self, path: &str, source: &str) -> String {
        self.revision(path, source.as_bytes())
    }
    pub fn base_changed(&self, path: &str, rev: &str) -> bool {
        self.read_definition(path)
            .ok()
            .is_none_or(|source| self.revision(path, source.as_bytes()) != rev)
    }
    /// Reordering may move a unique literal name. Never substitute another
    /// view when the requested name has disappeared or become ambiguous.
    pub fn refresh_base(
        &self,
        path: &str,
        index: usize,
        name: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Result<(usize, Document)> {
        self.base_selected(path, index, name, cancelled)
    }

    pub(crate) fn base_view_catalog(source: &str) -> Result<Vec<ViewInfo>> {
        let def: Definition =
            serde_saphyr::from_str(source.trim_start_matches('\u{feff}')).map_err(err)?;
        if def.views.len() > 128 {
            return Err("Больше 128 представлений".into());
        }
        Ok(diagnostics::inspect(&def.views, None).0)
    }

    pub(crate) fn view_names(source: &str) -> Result<Vec<Option<String>>> {
        let def: Definition =
            serde_saphyr::from_str(source.trim_start_matches('\u{feff}')).map_err(err)?;
        Ok(def
            .views
            .iter()
            .map(|v| v["name"].as_str().map(str::to_owned))
            .collect())
    }

    pub(crate) fn named_views(source: &str, name: &str) -> Result<Vec<usize>> {
        Ok(Self::view_names(source)?
            .into_iter()
            .enumerate()
            .filter_map(|(i, n)| (n.as_deref() == Some(name)).then_some(i))
            .take(2)
            .collect())
    }
    fn base_in(
        &self,
        path: &str,
        index: usize,
        name: Option<&str>,
        context: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<(usize, Document)> {
        let source = self.read_definition(path)?;
        let index = if let Some(name) = name {
            match Self::named_views(&source, name)?.as_slice() {
                [id] => *id,
                [] => return Err(format!("Представление «{name}» не найдено")),
                _ => return Err(format!("Несколько представлений с именем «{name}»")),
            }
        } else {
            index
        };
        self.base_snapshot(path, source, index, context, cancelled)
    }

    fn base_snapshot(
        &self,
        path: &str,
        source: String,
        index: usize,
        context: &str,
        cancelled: impl Fn() -> bool,
    ) -> Result<(usize, Document)> {
        let rev = self.base_source_revision(path, &source);
        let mut doc = self.source_in(source, index, Some(context), cancelled)?;
        doc.origin = Some((rev, index));
        Ok((index, doc))
    }

    /// Read-only evaluation of an in-memory definition against this vault's index.
    pub fn base_source(
        &self,
        source: String,
        index: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<Document> {
        self.source_in(source, index, None, cancelled)
    }
    fn source_in(
        &self,
        source: String,
        index: usize,
        context: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Document> {
        self.source_with_column(source, index, context, None, cancelled)
    }
    fn source_with_column(
        &self,
        source: String,
        index: usize,
        context: Option<&str>,
        preview_key: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Document> {
        if source.len() > 1_048_576 {
            return Err("Описание базы больше 1 МиБ".into());
        }
        let mut views = vec![];
        let mut view_info = vec![];
        let mut unique_name = None;
        let mut rows_watch = RowWatch::default();
        let linked_watch = std::cell::RefCell::new(RowWatch::default());
        let mut plan = Plan::with_language(self.base_language());
        let table = (|| {
            let def: Definition =
                serde_saphyr::from_str(source.trim_start_matches('\u{feff}')).map_err(err)?;
            if def.views.len() > 128 {
                return Err("Больше 128 представлений".into());
            }
            if let Some(name) = def.views.get(index).and_then(|v| v["name"].as_str())
                && def
                    .views
                    .iter()
                    .filter(|v| v["name"].as_str() == Some(name))
                    .count()
                    == 1
            {
                unique_name = Some(name.to_owned());
            }
            let (catalog, selected) = diagnostics::inspect(&def.views, Some(index));
            view_info = catalog;
            views = view_info
                .iter()
                .map(|v| v.name.as_deref().unwrap_or("Без названия").to_owned())
                .collect();
            let (mut view, presentation, ranks) = selected.ok_or_else(|| {
                view_info
                    .get(index)
                    .and_then(|v| v.issue.as_ref())
                    .map(|issue| format!("{} · {}", issue.path, issue.message))
                    .unwrap_or_else(|| "Представление отсутствует".into())
            })?;
            let image_key = view
                .image
                .as_ref()
                .filter(|k| matches!(view.kind.as_str(), "cards" | "kanban") && !k.is_empty());
            if view.order.is_empty() {
                view.order.push("file.name".into())
            }
            // The extra preview column is never persisted. Keep the saved sort indices intact.
            if let Some(key) = preview_key
                && !view.order.iter().any(|k| k == key)
            {
                view.order.push(key.to_owned());
            }
            let filters = [
                Expr::filter(&def.filters, 0)?,
                Expr::filter(&view.filters, 0)?,
            ];
            for filter in &filters {
                plan.check(filter, &def.formulas, 0)?
            }
            for key in view
                .order
                .iter()
                .chain(view.group_by.iter().map(|g| &g.property))
                .chain(view.sort.iter().map(|s| &s.property))
                .chain(image_key)
            {
                plan.check(&Expr::Key(key.clone()), &def.formulas, 0)?;
            }
            let summaries = views::Summaries::compile(&view, &def.summaries, &mut plan)?;
            let title = |key: &str| {
                def.properties
                    .get(key)
                    .and_then(|p| p["displayName"].as_str())
                    .unwrap_or_else(|| label(key))
                    .to_owned()
            };
            let headers = view.order.iter().map(|key| title(key)).collect();
            // The mapping is keyed by property identifiers, never display labels.
            let widths = view
                .order
                .iter()
                .map(|key| rename::width::width(key, &view.column_size))
                .collect();
            let group_label = view.group_by.as_ref().map(|g| title(&g.property));
            let descending = view
                .group_by
                .as_ref()
                .is_some_and(|g| matches!(g.direction, Direction::Desc));
            let mut scan = crate::index::Scan::default();
            if plan.localized {
                rows_watch.language = Some(plan.language);
            }
            if plan.minute || plan.daily {
                rows_watch.start_clock(plan.clock.get_or_init(temporal::clock), plan.minute);
            }
            let mut relations = if plan.backlinks {
                backlinks::Relations::build(
                    self,
                    &mut rows_watch,
                    &mut scan,
                    plan.links,
                    &cancelled,
                )?
            } else {
                backlinks::Relations::default()
            };
            // Index expressions may compute their field at runtime. Avoid scanning
            // the vault for unrelated map keys and branches that never execute.
            let deferred = std::cell::OnceCell::new();
            let eager = plan.backlinks.then_some(&relations.incoming);
            let lookup = |path: &str| -> Result<Value> {
                let incoming = match eager {
                    Some(index) => index,
                    None => {
                        &deferred
                            .get_or_init(|| {
                                backlinks::Relations::build(
                                    self,
                                    &mut linked_watch.borrow_mut(),
                                    &mut crate::index::Scan::default(),
                                    false,
                                    &cancelled,
                                )
                            })
                            .as_ref()
                            .map_err(Clone::clone)?
                            .incoming
                    }
                };
                let sources = incoming.get(path).map_or(&[][..], Vec::as_slice);
                if sources.len() > 32_768
                    || sources.iter().map(|p| p.len() + 176).sum::<usize>() > 4 * 1024 * 1024
                {
                    return Err("Слишком большой список обратных ссылок Bases".into());
                }
                Ok(Value::Array(
                    sources.iter().map(|p| computed::indexed(p, "")).collect(),
                ))
            };
            let query = expr::Query {
                plan: &plan,
                incoming: &lookup,
            };
            let mut partial = relations.partial;
            let mut context = context.map(|path| File::new(path, self));
            if plan.context {
                let host = context
                    .as_mut()
                    .ok_or("Для this требуется файл базы или заметка")?;
                if let Some(paths) = relations.incoming.get(host.path) {
                    host.incoming = paths;
                }
                if plan.context_metadata {
                    rows_watch.metadata(host, self, &mut scan)
                }
                if plan.context_fields || plan.context_tags || plan.context_links {
                    rows_watch.load(host, self, plan.context_tags, plan.context_links, None)?;
                    if host.incomplete_yaml {
                        if plan.context_fields {
                            return Err(format!("Не удалось прочитать свойства · {}", host.path));
                        }
                        partial.insert(host.path);
                    }
                }
            }
            let scan_tags = plan.tags;
            let read_links = plan.links && !plan.backlinks;
            let need = plan.fields || scan_tags || read_links;
            let properties: Vec<_> = view.order.iter().map(|key| property_name(key)).collect();
            let has_properties = properties.iter().any(Option::is_some);
            let mut group_choices = GroupChoices::from_order(view.group_order.as_deref());
            // Folder moves need a displayed file identity even when no
            // metadata columns are present in the view.
            let folder_board = view.kind == "kanban"
                && view
                    .group_by
                    .as_ref()
                    .is_some_and(|g| g.property == "file.folder");
            // Reuse a displayed list key when the saved sort uses that property.
            // Hidden sort properties get their own slots beyond the visible columns.
            let visible_slots: BTreeMap<_, _> =
                view.order.iter().enumerate().map(|(i, k)| (k, i)).collect();
            let sort_slots: Vec<_> = view
                .sort
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    visible_slots
                        .get(&s.property)
                        .copied()
                        .unwrap_or(view.order.len() + i)
                })
                .collect();
            // Only a hidden group absent from the sort specification needs
            // another key. Visible and saved sort columns already retain it.
            let group_slot = view
                .group_by
                .as_ref()
                .and_then(|g| {
                    visible_slots.get(&g.property).copied().or_else(|| {
                        view.sort
                            .iter()
                            .position(|s| s.property == g.property)
                            .map(|i| sort_slots[i])
                    })
                })
                .unwrap_or(usize::MAX);
            let mut rows: Vec<Row> = Vec::new();
            let mut representatives = BTreeMap::<[u8; 16], usize>::new();
            let mut skipped = 0;
            let mut bytes = 0;
            for p in self.paths.iter().chain(&self.canvases).chain(&self.assets) {
                if cancelled() {
                    return Err("Отменено".into());
                }
                if view.group_by.is_none()
                    && view.sort.is_empty()
                    && view.limit.is_some_and(|n| rows.len() >= n)
                {
                    break;
                }
                let mut file = File::new(p, self);
                if let Some(paths) = relations.incoming.get(p.as_str()) {
                    file.incoming = paths;
                }
                if plan.links && plan.backlinks {
                    if relations.failed.contains(p.as_str()) {
                        skipped += 1;
                        continue;
                    }
                    if let Some(links) = relations.outgoing.remove(p.as_str()) {
                        file.links = links;
                    }
                }
                if plan.metadata || folder_board {
                    rows_watch.metadata(&mut file, self, &mut scan)
                }
                if need
                    && rows_watch
                        .load(&mut file, self, scan_tags, read_links, Some(&mut scan))
                        .is_err()
                {
                    skipped += 1;
                    continue;
                }
                if file.incomplete_yaml {
                    partial.insert(p);
                    if plan.fields {
                        skipped += 1;
                        continue;
                    }
                }
                let mut eval = query.evaluator(&file, context.as_ref());
                let error = |msg: String| format!("{p} · {msg}");
                if !eval.test(&filters[0]).map_err(error)?
                    || !eval.test(&filters[1]).map_err(error)?
                {
                    continue;
                }
                let mut structured_order = Vec::new();
                let mut rank = None;
                let mut group_key = Scalar::Other;
                let mut choice_index = None;
                let mut group_identity = None;
                let mut group_icons = Vec::new();
                let mut group_html = Vec::new();
                let group = if let Some(g) = &view.group_by {
                    let val = eval.column(&g.property).map_err(error)?;
                    let rank_value = temporal::display(&val).map(Value::String).or_else(|| {
                        computed::icon_name(&val)
                            .or_else(|| html::text(&val))
                            .map(Value::from)
                    });
                    let item = rank_value.as_ref().unwrap_or(&val);
                    let key = views::rank_key(item);
                    choice_index = group_choices.observe(item, &key);
                    if let Some(order) = &ranks {
                        let Some(i) = order.get(&key?) else {
                            continue;
                        };
                        rank = Some(*i);
                    }
                    if group_slot == usize::MAX
                        && let Some(key) = expr::order::StructuredOrder::read(&val, &mut bytes)
                    {
                        structured_order.push((group_slot, key));
                    }
                    group_key = Scalar::read(&val);
                    group_identity = folds::value_identity(&val);
                    // Use a single caption and its matching UTF-8 decorations for all
                    // aliases of the same target, even after sorting by another column.
                    let text = if let Some(first) =
                        group_identity.and_then(|id| representatives.get(&id))
                    {
                        let row = &rows[*first];
                        group_icons.clone_from(&row.group_icons);
                        group_html.clone_from(&row.group_html);
                        row.group.clone().unwrap_or_default()
                    } else if let Some(label) = group_choices::empty_caption(&val) {
                        label.to_owned()
                    } else {
                        file.display_parts(&g.property, val, &mut group_icons, &mut group_html)
                    };
                    if let Some(id) = group_identity {
                        bytes += 16;
                        if let std::collections::btree_map::Entry::Vacant(slot) =
                            representatives.entry(id)
                        {
                            bytes += 48;
                            slot.insert(rows.len());
                        }
                    }
                    bytes += std::mem::size_of_val(group_html.as_slice());
                    bytes += text.len() + group_icons.len() * std::mem::size_of::<CellIcon>();
                    Some(text)
                } else {
                    None
                };
                let mut sort_keys = Vec::new();
                for (s, &slot) in view.sort.iter().zip(&sort_slots) {
                    let v = eval.column(&s.property).map_err(error)?;
                    if slot >= view.order.len()
                        && let Some(key) = expr::order::StructuredOrder::read(&v, &mut bytes)
                    {
                        structured_order.push((slot, key));
                    }
                    let scalar = Scalar::read(&v);
                    let text = file.display(&s.property, v);
                    bytes += text.len() + std::mem::size_of::<(String, Scalar, usize)>();
                    if bytes > 32 * 1024 * 1024 {
                        return Err("Слишком большая таблица. Уточните фильтр".into());
                    }
                    sort_keys.push((text, scalar, slot));
                }
                let cover = if let Some(key) = image_key {
                    self.base_cover(p, eval.column(key).map_err(error)?)
                } else {
                    None
                };
                if let Some(Cover::Image(path) | Cover::Remote(path)) = &cover {
                    bytes += path.len()
                }
                let mut checks = Vec::new();
                let mut summary_values = Vec::new();
                let mut cells = Vec::new();
                let mut link_cells = BTreeMap::new();
                let mut image_cells = BTreeMap::new();
                let mut icon_cells = BTreeMap::new();
                let mut html_cells = BTreeMap::new();
                let mut scalars = Vec::new();
                for key in &view.order {
                    let val = eval.column(key).map_err(error)?;
                    let links =
                        computed::cell_links(&file, context.as_ref(), key, &val, &mut bytes)?;
                    if !links.is_empty() {
                        link_cells.insert(cells.len(), links);
                    }
                    let items = val
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or(std::slice::from_ref(&val));
                    if !items.is_empty()
                        && let Some(paths) = items
                            .iter()
                            .map(computed::gallery_source)
                            .collect::<Option<Vec<_>>>()
                    {
                        bytes += paths.iter().map(|p| p.len() + 32).sum::<usize>();
                        image_cells.insert(cells.len(), paths);
                    }
                    checks.push(val.as_bool());
                    scalars.push(Scalar::read(&val));
                    if let Some(key) = expr::order::StructuredOrder::read(&val, &mut bytes) {
                        structured_order.push((cells.len(), key));
                    }
                    if summaries.needs_value(cells.len()) {
                        bytes += expr::weight(&val, 0)?;
                        summary_values.push(val.clone());
                    }
                    let mut icons = Vec::new();
                    let mut html_runs = Vec::new();
                    let cell = file.display_parts(key, val, &mut icons, &mut html_runs);
                    if !html_runs.is_empty() {
                        bytes += 64 + std::mem::size_of_val(html_runs.as_slice());
                        html_cells.insert(cells.len(), html_runs);
                    }
                    if !icons.is_empty() {
                        bytes += 64 + icons.len() * std::mem::size_of::<CellIcon>();
                        icon_cells.insert(cells.len(), icons);
                    }
                    bytes += cell.len() + 40;
                    if bytes > 32 * 1024 * 1024 {
                        return Err("Слишком большая таблица. Уточните фильтр".into());
                    }
                    cells.push(cell);
                }

                bytes += p.len();
                if bytes > 32 * 1024 * 1024 {
                    return Err("Слишком большая таблица. Уточните фильтр".into());
                }
                let property_presence = if has_properties && plan.fields && self.paths.contains(p) {
                    bytes += properties.len() * std::mem::size_of::<Option<bool>>();
                    if bytes > 32 * 1024 * 1024 {
                        return Err("Слишком большая таблица. Уточните фильтр".into());
                    }
                    properties
                        .iter()
                        .map(|name| name.map(|n| file.note_value(n).is_some()))
                        .collect()
                } else {
                    Box::default()
                };
                structured_order.sort_unstable_by_key(|entry| entry.0);
                rows.push(Row {
                    property_presence,
                    group_choice: choice_index.unwrap_or(usize::MAX),
                    saved_order: 0,
                    summary_values: summary_values.into_boxed_slice(),
                    path: p.clone(),
                    link_cells,
                    image_cells,
                    icon_cells,
                    html_cells,
                    cells,
                    scalars,
                    group,
                    group_icons,
                    group_html,
                    group_key,
                    group_slot,
                    group_identity,
                    rank,
                    checks,
                    sort_keys,
                    structured_order: structured_order.into_boxed_slice(),
                    cover,
                });
            }
            let mut table = Table {
                random_sample: plan
                    .randomized
                    .then(|| format!("{:032x}", fastrand::u128(..))),
                keys: view.order.clone(),
                presentation,
                kanban: view.kind == "kanban",
                summaries: BTreeMap::new(),
                summary_rules: view
                    .order
                    .iter()
                    .map(|k| {
                        view.summaries
                            .get(k)
                            .map(|name| (name.clone(), def.summaries.contains_key(name)))
                    })
                    .collect(),
                group_column: view
                    .group_by
                    .as_ref()
                    .and_then(|g| view.order.iter().position(|key| key == &g.property)),
                directions: view
                    .sort
                    .iter()
                    .map(|s| matches!(s.direction, Direction::Desc))
                    .collect(),
                headers,
                widths,
                rows,
                skipped,
                incomplete_backlinks: relations.failed.len(),
                incomplete_yaml: partial.len(),
                group_property: view.group_by.as_ref().map(|g| g.property.clone()),
                group_label,
                group_choices,
                empty_groups: Vec::new(),
                groups: Default::default(),
                descending,
            };
            if table.group_label.is_some() || !view.sort.is_empty() {
                table.sort(None, false)
            }
            if let Some(order) = &view.group_order {
                table.place_empty_groups(order, view.limit);
            } else if table.group_label.is_some() {
                table.group_choices.match_rows(&mut table.rows);
            }
            if let Some(n) = view.limit {
                table.rows.truncate(n)
            }
            if let Some(group) = &view.group_by {
                table.groups = folds::Groups::new(
                    &group.property,
                    &table.rows,
                    view.group_order.as_deref().unwrap_or_default(),
                );
            }
            for (position, row) in table.rows.iter_mut().enumerate() {
                row.saved_order = position;
            }
            let base = File::new(context.as_ref().map_or("", |f| f.path), self);
            table.summaries = summaries.render(
                &view,
                &mut table.rows,
                &query,
                &base,
                context.as_ref(),
                &cancelled,
            )?;
            if let Some(Ok(index)) = deferred.get() {
                table.incomplete_backlinks = index.failed.len();
                partial.extend(index.partial.iter().copied());
                table.incomplete_yaml = partial.len();
            }
            Ok(table)
        })();
        rows_watch.merge_rows(linked_watch.into_inner());
        plan.finish_linked(&mut rows_watch);
        Ok(Document {
            rows_watch: std::sync::Arc::new(rows_watch),
            origin: None,
            unique_name,
            revision: position_revision(&source, index),
            display_revision: blake3::hash(source.as_bytes()).to_hex().to_string(),
            source,
            views,
            view_info,
            table,
        })
    }
}
