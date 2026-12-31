use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Source {
    Canonical,
    MainPosition(usize),
    Group(usize),
    GroupMirror(usize, usize),
    WindowMirror(usize, usize),
    BlankMirror(usize, usize),
}

#[derive(Clone, Copy)]
pub(super) struct Row<'a> {
    source: Source,
    view: &'a vault::View,
    footer: Option<&'a vault::DocumentFooter>,
}

fn visit(v: &vault::Visit) -> Option<&vault::View> {
    match v {
        vault::Visit::Path(_) => None,
        vault::Visit::At(v) | vault::Visit::Linked { view: v, .. } => Some(v),
    }
}

pub(super) fn rows<'a>(data: &'a Layout) -> Vec<Row<'a>> {
    let mut out: Vec<_> = data
        .tabs
        .iter()
        .map(|view| Row {
            source: Source::Canonical,
            footer: data.document_footers.get(&view.path),
            view,
        })
        .collect();
    let mut add = |source, view| {
        out.push(Row {
            source,
            view,
            footer: None,
        })
    };
    for (&index, v) in &data.main_positions {
        if let Some(view) = visit(v) {
            add(Source::MainPosition(index + 1), view);
        }
    }
    for (i, pane) in preview::groups(data).enumerate() {
        for view in &pane.other {
            add(Source::Group(i + 2), view);
        }
    }
    let mut mirrors = |map: &'a BTreeMap<usize, vault::Visit>, source: &dyn Fn(usize) -> Source| {
        for (&slot, v) in map {
            if let Some(view) = visit(v) {
                add(source(slot + 1), view);
            }
        }
    };
    mirrors(&data.main_mirrors, &|slot| Source::GroupMirror(1, slot));
    mirrors(&data.secondary_mirrors, &|slot| {
        Source::GroupMirror(2, slot)
    });
    for (&branch, map) in &data.branch_mirrors {
        mirrors(map, &|slot| Source::GroupMirror(branch + 3, slot));
    }
    for (&leader, map) in &data.window_mirrors {
        mirrors(map, &|slot| Source::WindowMirror(leader + 1, slot));
    }
    for (index, w) in data.blank_windows.iter().enumerate() {
        mirrors(&w.mirrors, &|slot| Source::BlankMirror(index + 1, slot));
    }
    out
}

impl Row<'_> {
    fn owner(&self) -> (&'static str, Option<usize>, Option<usize>) {
        match self.source {
            Source::Canonical => ("canonical", None, None),
            Source::MainPosition(i) => ("mainPosition", Some(i), None),
            Source::Group(i) => ("group", Some(i), None),
            Source::GroupMirror(i, s) => ("groupMirror", Some(i), Some(s)),
            Source::WindowMirror(i, s) => ("windowMirror", Some(i), Some(s)),
            Source::BlankMirror(i, s) => ("blankMirror", Some(i), Some(s)),
        }
    }
    pub(super) fn record(&self) -> Value {
        let v = self.view;
        let (source, index, slot) = self.owner();
        json!({"kind":"noteState","source":source,"sourceIndex":index,"mirrorSlot":slot,
            "path":v.path,"revision":v.revision,"documentFooter":self.footer,"outline":v.outline,"editorFolds":v.editor_folds,
            "readingFolds":v.reading_folds,"detachedReading":v.detached_reading,
            "selections":v.selections,"tableAnchorRightOverride":v.table_anchor_right,
            "scroll":v.scroll,"scrollAnchor":v.scroll_anchor,"blockScroll":v.block_scroll,"liveOverride":v.live_override,
            "readingY":v.reading_y,"readingAnchor":v.reading_anchor})
    }
    pub(super) fn caption(&self, l: vault::UiLanguage) -> String {
        let v = self.view;
        let mut line = match self.source {
            Source::Canonical => l.text("Заметка", "Note").to_owned(),
            Source::MainPosition(i) => format!(
                "{} {i}",
                l.text("Главная позиция вкладки", "Main position for tab")
            ),
            Source::Group(i) => format!("{} {i}", l.text("Группа", "Group")),
            Source::GroupMirror(i, s) => format!(
                "{} {i} · {} {s}",
                l.text("Группа", "Group"),
                l.text("Связанная вкладка", "Linked tab")
            ),
            Source::WindowMirror(i, s) => format!(
                "{} {i} · {} {s}",
                l.text("Окно вкладки", "Tab window"),
                l.text("Связанная вкладка", "Linked tab")
            ),
            Source::BlankMirror(i, s) => format!(
                "{} {i} · {} {s}",
                l.text("Пустое окно", "Blank window"),
                l.text("Связанная вкладка", "Linked tab")
            ),
        };
        line.push_str(&format!(" · {}", v.path));
        if let Some(live) = v.live_override {
            line.push_str(if live {
                " · Live Preview"
            } else {
                l.text(" · исходник", " · source mode")
            });
        }
        if v.block_scroll
            && let Some((at, part)) = v.scroll_anchor
        {
            line.push_str(&format!(
                " · {} {at} · {:.2}%",
                l.text("Блок с байта", "Block at byte"),
                part as f32 / 100.
            ));
        }
        if let Some(o) = &v.outline {
            line.push_str(&format!(
                " · {} {}–{} · {} {} · {} px",
                l.text("Структура", "Outline"),
                o.start + 1,
                o.start.saturating_add(o.limit),
                l.text("Свёрнуто", "Folded"),
                o.folded.len(),
                o.scroll_y
            ));
            if o.follow_paused {
                line.push_str(l.text(" · слежение приостановлено", " · following paused"));
            }
            if let Some(f) = &o.filter {
                let query = f.query.chars().take(80).collect::<String>();
                let tail = if query.len() < f.query.len() {
                    "…"
                } else {
                    ""
                };
                line.push_str(&format!(" · «{query}{tail}» · {} px", f.scroll_y));
            }
        }
        if let Some(f) = &v.editor_folds {
            line.push_str(&format!(
                " · {} {}/{}",
                l.text("Редактор · свёрнуто", "Editor · folded"),
                f.ranges.iter().filter(|r| r.2).count(),
                f.ranges.len()
            ));
        }
        for (label, folds) in [
            (l.text("Чтение", "Reading"), v.reading_folds.as_ref()),
            (
                l.text("Чтение в окне", "Window reading"),
                v.detached_reading.as_ref().and_then(|d| d.folds.as_ref()),
            ),
        ] {
            if let Some(f) = folds {
                line.push_str(&format!(
                    " · {label} · {} {}/{}",
                    l.text("свёрнуто", "folded"),
                    f.states.iter().filter(|&&b| b != 0).count(),
                    f.states.len()
                ));
            }
        }
        if let Some(&(a, b, rev)) = v.selections.first() {
            line.push_str(&format!(
                " · {} {}",
                l.text("Байт", "Byte"),
                if rev { a } else { b }
            ));
            if a != b {
                line.push_str(&format!(" ({a}–{b})"));
            }
            if v.selections.len() > 1 {
                line.push_str(&format!(" +{}", v.selections.len() - 1));
            }
        }
        if let Some(footer) = self.footer.filter(|f| f.visible) {
            line.push_str(&format!(
                " · {} {} px",
                l.text("Ссылки под заметкой", "In-document backlinks"),
                footer.height
            ));
        }
        line
    }
    pub(super) fn has_structure(&self) -> bool {
        let v = self.view;
        v.block_scroll
            || v.live_override.is_some()
            || self.footer.is_some_and(|f| f.visible)
            || v.outline.is_some()
            || v.editor_folds.is_some()
            || v.reading_folds.is_some()
            || v.detached_reading
                .as_ref()
                .is_some_and(|d| d.folds.is_some())
    }
}

// Keep a short, one-based sample for the review. The paged record has all indices.
#[derive(PartialEq, Default)]
struct Samples {
    headings: Vec<usize>,
    lines: Vec<u32>,
}
impl Samples {
    fn between(view: &vault::View, other: Option<&vault::View>) -> Self {
        let mut sample = Self::default();
        if let Some(tree) = &view.outline {
            let previous = other.and_then(|v| v.outline.as_ref());
            sample.headings = tree
                .folded
                .iter()
                .filter(|n| previous.is_none_or(|old| old.folded.binary_search(n).is_err()))
                .take(5)
                .map(|n| n.saturating_add(1))
                .collect();
        }
        if let Some(folds) = &view.editor_folds {
            let previous = other.and_then(|v| v.editor_folds.as_ref());
            sample.lines = folds
                .ranges
                .iter()
                .filter(|r| {
                    previous.is_none_or(|old| {
                        old.ranges
                            .binary_search_by_key(&r.0, |x| x.0)
                            .ok()
                            .is_none_or(|i| old.ranges[i] != **r)
                    })
                })
                .take(5)
                .map(|r| r.0.saturating_add(1))
                .collect();
        }
        sample
    }
}

fn numbers<T: ToString>(values: &[T]) -> String {
    let mut list = values
        .iter()
        .take(4)
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    if values.len() > 4 {
        list.push_str(", …");
    }
    list
}

#[derive(PartialEq)]
pub(super) struct Difference {
    samples: Samples,
    source: Source,
    view: vault::View,
    footer: Option<vault::DocumentFooter>,
    fields: Vec<&'static str>,
}

impl Difference {
    fn row(&self) -> Row<'_> {
        Row {
            source: self.source,
            view: &self.view,
            footer: self.footer.as_ref(),
        }
    }
    pub(super) fn record(&self) -> Value {
        let mut row = self.row().record();
        row["changedFields"] = json!(self.fields);
        row
    }
    pub(super) fn caption(&self, l: vault::UiLanguage) -> String {
        let names = self
            .fields
            .iter()
            .map(|&field| match field {
                "documentFooter" => l.text("Ссылки под заметкой", "In-document backlinks"),
                "outline" => l.text("Структура", "Outline"),
                "liveOverride" => l.text("Режим правки", "Editing mode"),
                "editorFolds" => l.text("Свёртки редактора", "Editor folds"),
                "readingFolds" => l.text("Свёртки чтения", "Reading folds"),
                "detachedReading" => l.text("Чтение в окне", "Window reading"),
                "selections" => l.text("Выделение", "Selection"),
                "tableAnchorRightOverride" => l.text("Угол таблицы", "Table anchor"),
                "revision" => l.text("Ревизия", "Revision"),
                "scroll" => l.text("Прокрутка редактора", "Editor scroll"),
                _ => l.text("Прокрутка чтения", "Reading scroll"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mut line = self.row().caption(l);
        if self.fields.contains(&"scroll") {
            line.push_str(&format!(" · {:?} px", self.view.scroll));
        }
        if self.fields.contains(&"readingY") {
            line.push_str(&format!(" · {} px", self.view.reading_y));
        }
        if !self.samples.headings.is_empty() {
            line.push_str(&format!(
                " · {} № {}",
                l.text("Заголовки", "Headings"),
                numbers(&self.samples.headings)
            ));
        }
        if !self.samples.lines.is_empty() {
            line.push_str(&format!(
                " · {} № {}",
                l.text("Строки", "Lines"),
                numbers(&self.samples.lines)
            ));
        }
        if names.is_empty() {
            line
        } else {
            format!("{names} · {line}")
        }
    }
}

pub(super) fn differences(before: &Layout, after: &Layout) -> Vec<preview::Change> {
    let mut old = rows(before)
        .into_iter()
        .map(|row| ((row.source, row.view.path.as_str()), row))
        .collect::<BTreeMap<_, _>>();
    let mut changes = Vec::new();
    let mut emit = |added, row: Row<'_>, fields: Vec<&'static str>, other: Option<&vault::View>| {
        changes.push(preview::Change::NoteState {
            added,
            state: Box::new(Difference {
                source: row.source,
                samples: Samples::between(row.view, other),
                view: row.view.clone(),
                footer: row.footer.cloned(),
                fields,
            }),
        })
    };
    for row in rows(after) {
        let b = row.view;
        let Some(prev) = old.remove(&(row.source, b.path.as_str())) else {
            emit(true, row, vec![], None);
            continue;
        };
        let a = prev.view;
        let fields: Vec<_> = [
            ("revision", a.revision != b.revision),
            ("documentFooter", prev.footer != row.footer),
            ("outline", a.outline != b.outline),
            ("liveOverride", a.live_override != b.live_override),
            ("editorFolds", a.editor_folds != b.editor_folds),
            ("readingFolds", a.reading_folds != b.reading_folds),
            ("detachedReading", a.detached_reading != b.detached_reading),
            ("selections", a.selections != b.selections),
            (
                "tableAnchorRightOverride",
                a.table_anchor_right != b.table_anchor_right,
            ),
            (
                "scroll",
                a.scroll != b.scroll
                    || a.scroll_anchor != b.scroll_anchor
                    || a.block_scroll != b.block_scroll,
            ),
            (
                "readingY",
                a.reading_y != b.reading_y || a.reading_anchor != b.reading_anchor,
            ),
        ]
        .into_iter()
        .filter_map(|(name, changed)| changed.then_some(name))
        .collect();
        if !fields.is_empty() {
            emit(false, prev, fields.clone(), Some(b));
            emit(true, row, fields, Some(a));
        }
    }
    for prev in old.into_values() {
        emit(false, prev, vec![], None);
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn footer_changes_belong_to_the_canonical_note_only() {
        let view: vault::View = serde_json::from_str(
            r#"{"path":"A.md","revision":"rev","selections":[],"scroll":[0,0],"pinned":false}"#,
        )
        .unwrap();
        let mut a = Layout::default();
        a.tabs.push(view.clone());
        a.main_mirrors.insert(0, vault::Visit::At(Box::new(view)));
        let mut b = a.clone();
        let mut footer = vault::DocumentFooter::new(true);
        footer.height = 504;
        footer.options.folded = [true, false];
        b.document_footers.insert("A.md".into(), footer);
        let changes = differences(&a, &b);
        assert_eq!(changes.len(), 2);
        let preview::Change::NoteState { added: true, state } = &changes[1] else {
            panic!()
        };
        assert_eq!(state.record()["changedFields"], json!(["documentFooter"]));
        assert_eq!(state.record()["documentFooter"]["height"], 504);
        assert!(rows(&b)[1].record()["documentFooter"].is_null());
        assert!(differences(&b, &b).is_empty());
    }

    #[test]
    fn outline_changes_are_scoped_to_the_saved_view() {
        let view:vault::View=serde_json::from_str(r#"{"path":"A.md","revision":"rev","selections":[[0,0,false]],"scroll":[0,0],"pinned":false,"outline":{"folded":[1,4],"limit":150,"scroll_y":0}}"#).unwrap();
        let mut a = Layout::default();
        a.tabs.push(view.clone());
        a.main_mirrors.insert(0, vault::Visit::At(Box::new(view)));
        let mut b = a.clone();
        let outline = b.tabs[0].outline.as_mut().unwrap();
        outline.folded = vec![2, 4];
        outline.filter = Some(vault::OutlineFilter {
            query: "тема".into(),
            scroll_y: 14,
        });
        let changes = differences(&a, &b);
        assert_eq!(changes.len(), 2);
        let preview::Change::NoteState {
            added: false,
            state: old,
        } = &changes[0]
        else {
            panic!()
        };
        let preview::Change::NoteState {
            added: true,
            state: new,
        } = &changes[1]
        else {
            panic!()
        };
        assert_eq!(old.samples.headings, [2]);
        assert_eq!(new.samples.headings, [3]);
        assert_eq!(new.record()["changedFields"], json!(["outline"]));
        assert_eq!(new.record()["outline"]["filter"]["query"], "тема");
        assert_eq!(rows(&b)[1].record()["source"], "groupMirror");
        assert!(differences(&b, &b).is_empty());
    }
}
