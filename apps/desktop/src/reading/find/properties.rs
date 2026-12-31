use super::*;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::sync::Weak;

#[derive(Clone, Copy, Hash)]
struct Hit {
    source: bool,
    position: Option<(usize, usize, usize)>,
    field: usize,
    item: Option<usize>,
    page: usize,
    start: usize,
    end: usize,
}

#[derive(Default)]
pub(super) struct Properties {
    // Each reading page owns one immutable set of YAML fields. Keep only offsets
    // and a weak identity here, never a second copy of the note or its values.
    index: RefCell<(Weak<()>, Vec<Hit>)>,
    current: Cell<Option<Hit>>,
    pub(super) count: Cell<usize>,
    pub(super) signature: Cell<u64>,
    hidden: Cell<bool>,
}

// Do not match the label against the destination when both contain the query.
fn label_start(raw: &str, label: &str) -> Option<usize> {
    let s = raw.trim_start();
    let s = s.strip_prefix('!').unwrap_or(s);
    let at = raw.len() - s.len();
    if let Some(wiki) = s.strip_prefix("[[") {
        let wiki = wiki.trim_end().strip_suffix("]]")?;
        if let Some((path, alias)) = wiki.split_once('|')
            && !alias.is_empty()
        {
            return alias.find(label).map(|i| at + 2 + path.len() + 1 + i);
        }
        return wiki.find(label).map(|i| at + 2 + i);
    }
    if s.trim_end() == label {
        return Some(at);
    }
    if s.trim_end()
        .strip_prefix('<')
        .and_then(|v| v.strip_suffix('>'))
        == Some(label)
    {
        return Some(at + 1);
    }
    let (caption, target) = s.strip_prefix('[')?.split_once("](")?;
    if caption == label {
        return Some(at + 1);
    }
    // A Markdown web link with an empty caption displays its URL. Only use
    // the destination prefix, never a repeated occurrence inside the title.
    if !caption.trim().is_empty() {
        return None;
    }
    let target = target.strip_prefix('<').unwrap_or(target);
    target
        .starts_with(label)
        .then_some(raw.len() - target.len())
}

impl Properties {
    pub(super) fn begin(&self) {
        self.count.set(0);
        self.current.set(None);
        self.hidden.set(false);
    }
    pub(super) fn current_hit(&self) -> bool {
        self.current.get().is_some()
    }
    pub(super) fn hidden(&self) -> bool {
        self.hidden.get()
    }
    pub(super) fn mapped_source(&self, map: &viewport::Page) -> Option<(u32, Range<usize>)> {
        let hit = self.current.get()?;
        let fields = if hit.source {
            &map.yaml
        } else {
            &map.properties
        }
        .get()?
        .as_ref()?;
        if self.hidden() || !self.index.borrow().0.ptr_eq(&Arc::downgrade(&fields.id)) {
            return None;
        }
        let (line, start, end) = hit.position?;
        if start >= end
            || end > map.source.len()
            || !map.source.is_char_boundary(start)
            || !map.source.is_char_boundary(end)
        {
            return None;
        }
        Some((u32::try_from(line.checked_sub(1)?).ok()?, start..end))
    }

    pub(super) fn source_range(&self) -> Option<Range<usize>> {
        let (_, start, end) = self.current.get()?.position?;
        Some(start..end)
    }
    pub(super) fn describe(&self) -> Option<Value> {
        Some(Self::describe_hit(self.current.get()?))
    }
    pub(super) fn at(&self, index: usize) -> Option<Value> {
        self.index
            .borrow()
            .1
            .get(index)
            .copied()
            .map(Self::describe_hit)
    }
    pub(super) fn attach_context(
        &self,
        index: usize,
        map: &viewport::Page,
        width: usize,
        item: &mut Value,
    ) -> Option<()> {
        let cache = self.index.borrow();
        let hit = cache.1.get(index)?;
        let fields = if hit.source {
            &map.yaml
        } else {
            &map.properties
        }
        .get()?
        .as_ref()?;
        if !cache.0.ptr_eq(&Arc::downgrade(&fields.id)) {
            return None;
        }
        let display;
        let text: &str = if let Some(lines) = &fields.source_lines {
            lines.get(hit.field)?
        } else {
            let field = fields.values.get(hit.field)?;
            if let Some(i) = hit.item {
                display = metadata::display_value(field.values.get(i)?);
                &display
            } else {
                &field.key
            }
        };
        crate::mcp_find::context::attach(item, text, hit.start..hit.end, Some(width))
    }
    fn describe_hit(hit: Hit) -> Value {
        let location = hit
            .position
            .map(|(line, start, end)| json!({"line":line,"startByte":start,"endByte":end}));
        if hit.source {
            return json!({"source":location,"sourceLine":hit.field+1,"page":hit.page,
                "startByte":hit.start,"endByte":hit.end});
        }
        json!({"source":location,"field":hit.field,"item":hit.item,"page":hit.page,
            "startByte":hit.start,"endByte":hit.end})
    }
}

impl Find {
    pub(in crate::reading) fn count_properties(
        &self,
        fields: &metadata::Fields,
        folded: bool,
        page: usize,
    ) -> Option<usize> {
        if self.body_only {
            return None;
        }
        let pattern = self.pattern.as_ref()?;
        let mut cache = self.properties.index.borrow_mut();
        let id = Arc::downgrade(&fields.id);
        if !cache.0.ptr_eq(&id) {
            let mut hits = Vec::new();
            for (p, segments) in fields.pages.iter().enumerate() {
                for &(i, start, end) in segments {
                    let mut record = |item: Option<usize>, text: &str, raw: Option<&str>| {
                        // Resolve a label once, even when it contains many matches.
                        let offset = match raw {
                            None => Some(0),
                            Some(_)
                                if item.is_some_and(|j| {
                                    fields.values[i].values[j].kind
                                        == vault::properties::Kind::DateTime
                                }) =>
                            {
                                Some(0)
                            }
                            Some(s) => label_start(s, text),
                        };
                        let found = |range: Range<usize>, original: Option<Range<usize>>| Hit {
                            source: fields.source_lines.is_some(),
                            position: original.and_then(|r| fields.source_position(i, item, r)),
                            field: i,
                            item,
                            page: p,
                            start: range.start,
                            end: range.end,
                        };
                        // A literal YAML boolean or ISO timestamp is a useful exact
                        // query too. Highlight the rendered value, never raw offsets.
                        if raw.is_some_and(|s| {
                            pattern.find(s).is_some_and(|m| m.range() == (0..s.len()))
                        }) {
                            hits.push(found(0..text.len(), raw.map(|s| 0..s.len())));
                        } else {
                            hits.extend(self.matches(pattern, text).map(|m| {
                                let original = if item.is_some_and(|j| {
                                    fields.values[i].values[j].kind
                                        == vault::properties::Kind::Boolean
                                }) {
                                    raw.map(|s| 0..s.len())
                                } else {
                                    offset.map(|at| at + m.start()..at + m.end())
                                };
                                found(m.range(), original)
                            }));
                        }
                    };
                    if let Some(lines) = &fields.source_lines {
                        record(None, &lines[i], None);
                        continue;
                    }
                    let field = &fields.values[i];
                    if start == 0 {
                        record(None, &field.key, None)
                    }
                    for (j, value) in field.values.iter().enumerate().take(end).skip(start) {
                        // Placeholders for empty values are UI hints, not note text.
                        if !value.text.is_empty() {
                            let display = metadata::display_value(value);
                            let raw =
                                (display.as_ref() != value.text).then_some(value.text.as_str());
                            record(Some(j), &display, raw);
                        }
                    }
                }
            }
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut signature = DefaultHasher::new();
            hits.hash(&mut signature);
            self.properties.signature.set(signature.finish());
            *cache = (id, hits);
        }
        // The metadata panel is always the first run in the document.
        if let Some(target) = self.transfer.pending_range()
            && let Some(index) = cache.1.iter().position(|hit| {
                hit.position
                    .is_some_and(|(_, a, b)| a == target.start && b == target.end)
            })
        {
            self.transfer.map_property(index);
        }
        self.count.set(cache.1.len());
        self.properties.count.set(cache.1.len());
        let hit = *cache.1.get(self.selected.get())?;
        self.properties.current.set(Some(hit));
        if self.reveal.get() {
            return Some(hit.page);
        }
        self.properties.hidden.set(folded || page != hit.page);
        None
    }

    pub(in crate::reading) fn property_hit(&self, field: usize, item: usize) -> bool {
        if self.pattern.is_none() {
            return false;
        }
        let key = (field, Some(item));
        self.properties
            .index
            .borrow()
            .1
            .binary_search_by_key(&key, |h| (h.field, h.item))
            .is_ok()
    }

    pub(in crate::reading) fn property_text(
        &self,
        field: usize,
        item: Option<usize>,
        value: String,
    ) -> StyledText {
        let text = StyledText::new(value);
        if self.pattern.is_none() {
            return text;
        }
        let cache = self.properties.index.borrow();
        let hits = &cache.1;
        let key = (field, item);
        let first = hits.partition_point(|h| (h.field, h.item) < key);
        let mut marks = Vec::new();
        for (index, h) in hits
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|(_, h)| (h.field, h.item) == key)
        {
            let range = h.start..h.end;
            let current = index == self.selected.get();
            if current && self.reveal.replace(false) {
                self.target
                    .set(Some((text.layout().clone(), range.clone())));
            }
            marks.push((range, match_style(current)));
        }
        text.with_highlights(marks)
    }
}
