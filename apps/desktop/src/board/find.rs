use super::*;
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::ops::Range;

const LIMIT: usize = 10_000;
const PAGE: usize = 6;
mod list;

#[derive(Clone, Copy, Default, PartialEq)]
enum Scope {
    #[default]
    All,
    Text,
    Files,
    Preview,
    Url,
    Groups,
    Edges,
}

impl Scope {
    const ITEMS: [(Self, &'static str, &'static str); 7] = [
        (Self::All, "all", "Везде"),
        (Self::Text, "text", "Текст"),
        (Self::Files, "files", "Пути"),
        (Self::Preview, "preview", "Просмотр"),
        (Self::Url, "url", "URL"),
        (Self::Groups, "groups", "Группы"),
        (Self::Edges, "edges", "Связи"),
    ];
    fn index(self) -> usize {
        Self::ITEMS.iter().position(|item| item.0 == self).unwrap()
    }
    fn matches(self, field: &str) -> bool {
        match self {
            Self::All => field != "rendered",
            Self::Text => field == "text",
            Self::Files => matches!(field, "file" | "subpath"),
            Self::Preview => matches!(field, "preview" | "rendered"),
            Self::Url => field == "url",
            Self::Groups => matches!(field, "group" | "background"),
            Self::Edges => field == "label",
        }
    }
}

struct Field {
    edge: bool,
    index: usize,
    name: &'static str,
    text: String,
    // In All, text nodes already contribute their editable source. Only
    // search the additional read-only excerpts in the rendered field.
    all_ranges: Vec<Range<usize>>,
}

impl Field {
    fn excerpt(&self, range: &Range<usize>) -> search::Excerpt {
        search::Excerpt::around(&self.text, range)
    }
}

struct Match {
    field: usize,
    span: Range<usize>,
    position: Option<(u32, usize)>,
}

#[derive(Default)]
struct Results {
    hits: Vec<Match>,
    edges: BTreeSet<usize>,
    nodes: BTreeSet<usize>,
    endpoints: BTreeSet<usize>,
    matched_preview: bool,
    unsupported_replace: bool,
    truncated: bool,
    invalid: bool,
}

fn scan(
    fields: &[Field],
    query: &str,
    sensitive: bool,
    whole: bool,
    scope: Scope,
    alive: std::sync::Weak<()>,
) -> Results {
    let mut result = Results::default();
    let Ok(regex) = regex::RegexBuilder::new(&regex::escape(query))
        .case_insensitive(!sensitive)
        .build()
    else {
        result.invalid = true;
        return result;
    };
    let word = |c: char| c.is_alphanumeric() || c == '_';
    for (field, source) in fields.iter().enumerate() {
        if alive.strong_count() == 0 {
            break;
        }
        if !scope.matches(source.name) {
            continue;
        }
        // Keep finding distinct objects beyond the excerpt limit.
        let indices = if source.edge {
            &mut result.edges
        } else {
            &mut result.nodes
        };
        if result.truncated && indices.contains(&source.index) {
            continue;
        }
        let text = &source.text;
        let mut cursor = search::CardCursor::default();
        let restricted = scope == Scope::All && !source.all_ranges.is_empty();
        let mut ranges = source.all_ranges.iter();
        let mut current = restricted.then(|| ranges.next()).flatten();
        let mut at = current.map_or(0, |r| r.start);
        while let Some(m) = regex.find_at(text, at) {
            if let Some(range) = current
                && m.end() > range.end
            {
                let Some(next) = ranges.next() else { break };
                at = next.start;
                current = Some(next);
                continue;
            }
            if alive.strong_count() == 0 {
                return result;
            }
            if whole
                && (text[..m.start()].chars().next_back().is_some_and(word)
                    || text[m.end()..].chars().next().is_some_and(word))
            {
                at = m.start() + text[m.start()..].chars().next().unwrap().len_utf8();
                continue;
            }
            result.matched_preview |= source.name == "preview";
            result.unsupported_replace |= !matches!(source.name, "text" | "group" | "label");
            indices.insert(source.index);
            if result.hits.len() == LIMIT {
                result.truncated = true;
                break;
            }
            let position = matches!(source.name, "text" | "group" | "label")
                .then(|| cursor.advance(text, m.start()));
            result.hits.push(Match {
                field,
                span: m.range(),
                position,
            });
            at = m.end();
        }
    }
    result
}

struct SearchSelection {
    nodes: BTreeSet<String>,
    edges: BTreeSet<String>,
}

impl SearchSelection {
    fn capture(v: &View) -> Option<Self> {
        let nodes: BTreeSet<_> = v
            .selection()
            .into_iter()
            .map(|index| v.data.nodes.get(index).map(|node| node.id.clone()))
            .collect::<Option<_>>()?;
        let mut edges = BTreeSet::new();
        if let Some(index) = v.selected_edge {
            edges.insert(v.data.edges.get(index)?.id.clone());
        }
        (!nodes.is_empty() || !edges.is_empty()).then_some(Self { nodes, edges })
    }

    fn current(&self, v: &View) -> bool {
        self.nodes.iter().all(|id| v.data.index.contains_key(id))
            && self
                .edges
                .iter()
                .all(|id| v.data.edges.iter().any(|e| e.id == *id))
    }
}

struct Anchor {
    edge: bool,
    id: String,
    field: &'static str,
    offset: usize,
    matched: String,
    marked: bool,
}

struct AfterReplace {
    step: vault::board::CanvasStep,
    edge: bool,
    index: usize,
    offset: usize,
}

// Window-local input entities and subscriptions cannot follow the document.
// Carry only search intent, never old result indices into the new board data.
pub(crate) struct SavedFind {
    deferred: bool,
    revision: String,
    query: SharedString,
    selection: Option<SearchSelection>,
    scope: Scope,
    sensitive: bool,
    whole: bool,
    list: bool,
    anchor: Option<Anchor>,
    index: usize,
}

pub(super) struct Find {
    after: Option<AfterReplace>,
    replacement: Option<(SharedString, SharedString)>,
    anchor: Option<Anchor>,
    reveal: std::rc::Rc<std::cell::Cell<bool>>,
    layout: std::cell::Cell<Option<(gpui::TextLayout, usize)>>,
    input: Entity<InputState>,
    _subscription: Subscription,
    fields: Arc<Vec<Field>>,
    query: SharedString,
    sensitive: bool,
    whole: bool,
    scope: Scope,
    selection: Option<SearchSelection>,
    missing_selection: bool,
    list: bool,
    results: Results,
    index: usize,
    pending: bool,
    generation: Arc<()>,
    serial: u64,
}

#[derive(Clone, Copy)]
enum Op {
    Reveal,
    Next,
    Previous,
    Case,
    Whole,
    Scope,
    Selection,
    RefreshSelection,
    ReplaceCurrent,
    ReplaceAll,
    List,
    Page(bool),
    SelectCards(SelectionKind),
    Select(usize),
    Close,
}

#[derive(Clone, Copy)]
enum SelectionKind {
    Nodes,
    Endpoints,
}

impl Find {
    pub(super) fn last_replacement(&self) -> Option<SharedString> {
        self.replacement
            .as_ref()
            .filter(|(query, _)| query == &self.query)
            .map(|(_, text)| text.clone())
    }

    pub(super) fn after_replacement(
        &mut self,
        step: &vault::board::CanvasStep,
        patch: &vault::board::CanvasTextPatch,
        replacement: &SharedString,
    ) {
        self.replacement = Some((self.query.clone(), replacement.clone()));
        self.after = Some(AfterReplace {
            step: step.clone(),
            edge: patch.edge,
            index: patch.index,
            offset: patch.spans[0].start + replacement.len(),
        });
    }
}

impl View {
    fn advance_replacement(&mut self) -> bool {
        let Some(f) = self.find.as_mut() else {
            return false;
        };
        let Some(next) = f.after.take() else {
            return false;
        };
        if !next.step.matches(&self.path, &self.data) || f.results.hits.is_empty() {
            return false;
        }
        // Fields are scanned in node order followed by edge order. Deleting a
        // match may remove the field itself, so avoid retaining field indices.
        f.index = f
            .results
            .hits
            .iter()
            .position(|hit| {
                let field = &f.fields[hit.field];
                // Group backgrounds follow the group's editable label.
                (
                    field.edge,
                    field.index,
                    field.name == "background",
                    hit.span.start,
                ) >= (next.edge, next.index, false, next.offset)
            })
            .unwrap_or(0);
        f.anchor = None;
        true
    }

    pub(super) fn find_endpoint(&self, index: usize) -> bool {
        self.find
            .as_ref()
            .is_some_and(|f| f.results.endpoints.contains(&index))
    }
    fn find_fields(&self, selection: Option<&SearchSelection>) -> Vec<Field> {
        let mut fields = Vec::new();
        for (index, n) in self.data.nodes.iter().enumerate() {
            if selection.is_some_and(|s| !s.nodes.contains(&n.id)) {
                continue;
            }
            let mut add = |name, text: &str| {
                if !text.is_empty() {
                    fields.push(Field {
                        edge: false,
                        index,
                        name,
                        text: text.into(),
                        all_ranges: Vec::new(),
                    });
                }
            };
            match &n.kind {
                Kind::Text { text } => {
                    add("text", text);
                    // Explicit preview searches include the rendered form. All searches
                    // retain one editable source hit per occurrence.
                    if let Some(preview) = self.previews.get(&n.id) {
                        if !preview.excerpts.is_empty() {
                            fields.push(Field {
                                edge: false,
                                index,
                                name: "preview",
                                text: preview.text.clone(),
                                // Parent ranges already include all descendants.
                                all_ranges: preview
                                    .excerpts
                                    .iter()
                                    .filter(|e| e.depth == 1)
                                    .map(|e| e.start_byte..e.end_byte)
                                    .collect(),
                            });
                        } else {
                            add("rendered", &preview.text);
                        }
                    }
                }
                Kind::Link { url } => add("url", url),
                Kind::Group {
                    label, background, ..
                } => {
                    if let Some(label) = label {
                        add("group", label);
                    }
                    if let Some(path) = background {
                        add("background", path);
                    }
                }
                Kind::File { file, subpath } => {
                    add("file", file);
                    if let Some(part) = subpath {
                        add("subpath", part);
                    }
                    if let Some(preview) = self.previews.get(&n.id) {
                        add("preview", &preview.text);
                    }
                }
            }
        }
        for (index, e) in self.data.edges.iter().enumerate() {
            if selection.is_some_and(|s| !s.edges.contains(&e.id)) {
                continue;
            }
            if let Some(label) = &e.label
                && !label.is_empty()
            {
                fields.push(Field {
                    edge: true,
                    index,
                    name: "label",
                    text: label.clone(),
                    all_ranges: Vec::new(),
                });
            }
        }
        fields
    }

    pub(super) fn find_hit(&self, edge: bool, index: usize) -> bool {
        self.find.as_ref().is_some_and(|f| {
            if edge {
                f.results.edges.contains(&index)
            } else {
                f.results.nodes.contains(&index)
            }
        })
    }

    pub(super) fn invalidate_find_display(&mut self) {
        if let Some(f) = self.find.as_mut() {
            f.serial = f.serial.wrapping_add(1);
            f.layout.set(None);
        }
    }

    pub(super) fn preview_hit(&self, id: &str) -> Option<Range<usize>> {
        let f = self.find.as_ref()?;
        if !matches!(&self.marked, Some(vault::CanvasMatch::Node(node)) if node == id) {
            return None;
        }
        let (field, hit, target) = self.result(f.index)?;
        (target == id && matches!(field.name, "preview" | "rendered")).then(|| hit.span.clone())
    }

    pub(super) fn preview_mark(&self, id: &str, part: Range<usize>) -> Option<Range<usize>> {
        let hit = self.preview_hit(id)?;
        let start = hit.start.max(part.start);
        let end = hit.end.min(part.end);
        (start < end).then(|| start - part.start..end - part.start)
    }

    pub(super) fn track_preview(&self, text: &StyledText, mark: Option<Range<usize>>) {
        if let Some(f) = &self.find
            && f.reveal.get()
            && let Some(mark) = mark
        {
            let previous = f.layout.take();
            f.layout
                .set(previous.or_else(|| Some((text.layout().clone(), mark.start))));
        }
    }

    pub(super) fn preview_layout(
        &self,
        id: &str,
    ) -> Option<(gpui::TextLayout, usize, std::rc::Rc<std::cell::Cell<bool>>)> {
        self.preview_hit(id)?;
        let f = self.find.as_ref()?;
        let (layout, at) = f.layout.take()?;
        Some((layout, at, f.reveal.clone()))
    }

    fn reveal_preview_hit(&mut self) {
        let Some(vault::CanvasMatch::Node(id)) = &self.marked else {
            return;
        };
        let Some(hit) = self.preview_hit(id) else {
            return;
        };
        let Some(card) = self.previews.get(id) else {
            return;
        };
        let id = id.clone();
        let mut open = BTreeSet::new();
        let first = card.blocks.partition_point(|b| b.text.end <= hit.start);
        for (i, owner) in card.blocks.iter().take(first).enumerate() {
            if owner.hides_later_block(first) {
                open.insert(i);
            }
        }
        for (i, b) in card
            .blocks
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|(_, b)| b.text.start < hit.end)
        {
            if matches!(&b.style,vault::board::CardStyle::Code(c) if c.folded && hit.end > b.text.start+b.displayed(&card.text).len())
            {
                open.insert(i);
            }
            let mut parent = b.parent;
            while let Some(p) = parent {
                let owner = &card.blocks[p];
                if matches!(&owner.style,vault::board::CardStyle::Callout(c) if c.fold == Some(true))
                {
                    open.insert(p);
                }
                parent = owner.parent;
            }
        }
        for i in open {
            self.set_card_fold(&id, i, false);
        }
        if let Some(f) = self.find.as_mut() {
            f.layout.set(None);
            f.reveal = std::rc::Rc::new(std::cell::Cell::new(true));
        }
    }

    fn remember_hit(&mut self) {
        let Some(f) = self.find.as_ref() else { return };
        let Some((field, hit, id)) = self.result(f.index) else {
            return;
        };
        let marked = match &self.marked {
            Some(vault::CanvasMatch::Node(node)) => !field.edge && node == id,
            Some(vault::CanvasMatch::Edge(edge)) => field.edge && edge == id,
            None => false,
        };
        let anchor = Anchor {
            edge: field.edge,
            id: id.into(),
            field: field.name,
            offset: hit.span.start,
            matched: field.text[hit.span.clone()].to_owned(),
            marked,
        };
        self.find.as_mut().unwrap().anchor = Some(anchor);
    }

    pub(super) fn defer_find(&mut self, mut saved: SavedFind) {
        if saved.revision != self.data.file_revision() {
            return;
        }
        saved.deferred = true;
        if let Some(anchor) = &mut saved.anchor {
            anchor.marked = false;
        }
        self.deferred_find = Some(Box::new(saved));
    }

    pub(super) fn park_find(&mut self, cx: Option<&App>) -> Option<SavedFind> {
        if self.find.is_none() {
            return self
                .deferred_find
                .take()
                .filter(|s| s.revision == self.data.file_revision())
                .map(|s| *s);
        }
        let f = self.suspend_find()?;
        let query = cx.map_or_else(|| f.query.clone(), |cx| f.input.read(cx).value());
        if query.len() > 4096 {
            return None;
        }
        let current = query == f.query;
        Some(SavedFind {
            deferred: false,
            revision: self.data.file_revision().to_owned(),
            query,
            selection: f.selection,
            scope: f.scope,
            sensitive: f.sensitive,
            whole: f.whole,
            list: f.list,
            anchor: if current { f.anchor } else { None },
            index: if current { f.index } else { 0 },
        })
    }

    pub(super) fn find_composing(&self, cx: &App) -> bool {
        self.group_composing(cx)
            || self
                .find
                .as_ref()
                .is_some_and(|f| f.input.read(cx).is_composing())
    }

    pub(super) fn suspend_find(&mut self) -> Option<Find> {
        self.remember_hit();
        let mut f = self.find.take()?;
        // Never attach indices or excerpts from an old revision to new objects.
        f.generation = Arc::new(());
        f.fields = Arc::default();
        f.results = Results::default();
        Some(f)
    }

    fn restore_hit(&mut self) {
        let Some(f) = self.find.as_mut() else { return };
        // An undo can bring every match back after Replace All.
        if f.results.hits.is_empty() {
            return;
        }
        let Some(anchor) = f.anchor.take() else {
            return;
        };
        let target = if anchor.edge {
            self.data.edges.iter().position(|edge| edge.id == anchor.id)
        } else {
            self.data.index.get(&anchor.id).copied()
        };
        let Some(target) = target else { return };
        let nearest = f
            .results
            .hits
            .iter()
            .enumerate()
            .filter(|(_, hit)| {
                let field = &f.fields[hit.field];
                field.edge == anchor.edge && field.index == target && field.name == anchor.field
            })
            .min_by_key(|(_, hit)| hit.span.start.abs_diff(anchor.offset));
        if let Some((index, hit)) = nearest {
            f.index = index;
            // Keep the viewport untouched and never arm a different match for editing.
            if anchor.marked
                && hit.span.start == anchor.offset
                && self.marked.is_none()
                && f.fields[hit.field].text[hit.span.clone()] == anchor.matched
            {
                self.mark_hit();
            }
        }
    }

    fn mark_hit(&mut self) -> bool {
        let Some(f) = &self.find else { return false };
        let Some((field, hit, id)) = self.result(f.index) else {
            return false;
        };
        let mark = if field.edge {
            vault::CanvasMatch::Edge(id.into())
        } else {
            vault::CanvasMatch::Node(id.into())
        };
        let mut excerpt = field.excerpt(&hit.span);
        excerpt.location = hit
            .position
            .map(|(line, column)| (line, column, hit.span.clone()));
        self.marked = Some(mark);
        self.excerpt = Some(excerpt);
        true
    }

    fn result(&self, index: usize) -> Option<(&Field, &Match, &str)> {
        let f = self.find.as_ref()?;
        let hit = f.results.hits.get(index)?;
        let field = &f.fields[hit.field];
        let id = if field.edge {
            &self.data.edges[field.index].id
        } else {
            &self.data.nodes[field.index].id
        };
        Some((field, hit, id))
    }

    fn can_replace_current(&self, cx: &App) -> bool {
        !self.read_only
            && self.mcp_idle()
            && self.find.as_ref().is_some_and(|f| {
                !f.pending
                    && !f.results.invalid
                    && !f.input.read(cx).is_composing()
                    && f.input.read(cx).value() == f.query
                    && self.result(f.index).is_some_and(|(field, hit, _)| {
                        matches!(field.name, "text" | "group" | "label")
                            && !field.text[hit.span.clone()].contains(['\r', '\n'])
                    })
            })
    }

    fn can_replace_hits(&self, cx: &App) -> bool {
        !self.read_only
            && self.mcp_idle()
            && self.find.as_ref().is_some_and(|f| {
                !f.pending
                    && !f.results.invalid
                    && !f.results.truncated
                    && !f.results.unsupported_replace
                    && !f.results.hits.is_empty()
                    && !f.input.read(cx).is_composing()
                    && f.query == f.input.read(cx).value()
            })
    }

    pub(super) fn replacement_patches(
        &self,
        current: Option<usize>,
        cx: &App,
    ) -> Result<Vec<vault::board::CanvasTextPatch>, &'static str> {
        let f = self.find.as_ref().ok_or("Open search first")?;
        let hits = if let Some(index) = current {
            if index != f.index || !self.can_replace_current(cx) {
                return Err("Choose the current text, group name or edge label match");
            }
            std::slice::from_ref(&f.results.hits[index])
        } else {
            if !self.can_replace_hits(cx) {
                return Err(
                    "Wait for complete results containing only text, group names and edge labels",
                );
            }
            f.results.hits.as_slice()
        };
        let mut patches = Vec::new();
        for group in hits.chunk_by(|a, b| a.field == b.field) {
            let field = &f.fields[group[0].field];
            let id = if field.edge {
                self.data.edges.get(field.index).map(|e| &e.id)
            } else {
                self.data.nodes.get(field.index).map(|n| &n.id)
            }
            .ok_or("Refresh Canvas")?;
            patches.push(vault::board::CanvasTextPatch {
                index: field.index,
                edge: field.edge,
                id: id.clone(),
                before: field.text.clone(),
                spans: group.iter().map(|h| h.span.clone()).collect(),
            });
        }
        Ok(patches)
    }

    fn match_json(
        &self,
        i: usize,
        cached: &mut Option<(usize, super::card_scroll::Displayed)>,
    ) -> Value {
        let Some((field, hit, id)) = self.result(i) else {
            return Value::Null;
        };
        let span = &hit.span;
        let excerpt = field.excerpt(span);
        let mut item = json!({"index":i,"id":id,"edge":field.edge,"field":field.name,"startByte":span.start,"endByte":span.end,
          "line":hit.position.map(|p| p.0),"column":hit.position.map(|p| p.1),
          "before":excerpt.before,"matched":excerpt.matched,"after":excerpt.after});
        if matches!(field.name, "preview" | "rendered")
            && let Some(card) = self.previews.get(id)
        {
            if cached
                .as_ref()
                .is_none_or(|(index, _)| *index != field.index)
            {
                *cached = Some((field.index, self.displayed_card(id, card)));
            }
            if let Some((_, layout)) = cached.as_ref() {
                item["display"] = layout.action(card, span.clone());
                item["previewToken"] = json!(layout.token);
                item["previewTruncated"] = json!(card.truncated);
                if let Some(e) = card.excerpt_at(span) {
                    item["embeddedNote"] = json!(e.path);
                    item["embedDepth"] = json!(e.depth);
                    item["embedStartByte"] = json!(e.start_byte);
                }
            }
        }
        item
    }

    pub(super) fn find_state(&self, w: &Window, cx: &App) -> Value {
        let mut state = if let Some(f) = &self.find {
            let field = f.input.read(cx);
            let (undo, redo) = field.field_history_steps();
            json!({"open":true,"focused":field.focus_handle(cx).is_focused(w),
            "fieldSelection":crate::mcp_find::field_selection(field),"undo":undo,"redo":redo,
            "composing":field.is_composing(),"query":(f.query.len()<=4096).then_some(f.query.as_str()),"caseSensitive":f.sensitive,"wholeWord":f.whole,
            "canReplaceCurrent":self.can_replace_current(cx),"canReplaceAll":self.can_replace_hits(cx),
            "selectionOnly":f.selection.is_some(),"selectionMissing":f.missing_selection,
            "scopeNodes":f.selection.as_ref().map_or(0, |s| s.nodes.len()),
            "scopeEdges":f.selection.as_ref().map_or(0, |s| s.edges.len()),
            "scope":Scope::ITEMS[f.scope.index()].1,"listOpen":f.list,"pageSize":PAGE,
            "listOffset":(f.list && !f.results.hits.is_empty()).then_some(f.index / PAGE * PAGE),
            "matchedNodes":f.results.nodes.len(),"matchedEdges":f.results.edges.len(),
            "endpointNodes":f.results.endpoints.len(),
            "objects":f.results.edges.len()+f.results.nodes.len(),"pending":f.pending,"invalid":f.results.invalid,"total":f.results.hits.len(),"truncated":f.results.truncated,
            "current":(!f.results.hits.is_empty()).then_some(f.index)})
        } else if let Some(saved) = self
            .deferred_find
            .as_ref()
            .filter(|s| s.revision == self.data.file_revision())
        {
            json!({"open":false,"deferred":{
                "query":saved.query,"scope":Scope::ITEMS[saved.scope.index()].1,
                "caseSensitive":saved.sensitive,"wholeWord":saved.whole,"list":saved.list,
                "selectionOnly":saved.selection.is_some(),"index":saved.index
            }})
        } else {
            json!({"open":false})
        };
        state["token"] = json!(mcp_session::digest_hex(
            &json!([
                self.path,
                self.data.file_revision(),
                self.selected_node,
                self.selected_edge,
                self.multi,
                self.deferred_find.as_ref().map(|s| (
                    s.selection.as_ref().map(|v| (&v.nodes, &v.edges)),
                    s.anchor
                        .as_ref()
                        .map(|a| (a.edge, &a.id, a.field, a.offset, &a.matched, a.marked)),
                )),
                self.find.as_ref().map(|f| (
                    format!("{:?}/{}", f.input.entity_id(), f.serial),
                    f.input.read(cx).editor_history()
                )),
                state
            ])
            .to_string()
        ));
        state
    }
}

impl Desk {
    pub(crate) fn start_canvas_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self
            .board
            .as_mut()
            .filter(|v| v.viewport_ready() && v.external.is_none() && !v.options_open)
        else {
            return;
        };
        let saved = v
            .deferred_find
            .take()
            .map(|s| *s)
            .or_else(|| self.canvas_cache.take_find(v))
            .filter(|s| s.revision == v.data.file_revision() && !v.read_only);
        let restoring = saved.is_some();
        self.open_canvas_find(saved, w, cx);
        if restoring && let Some(f) = self.board.as_ref().and_then(|v| v.find.as_ref()) {
            f.input.update(cx, |field, cx| field.focus(w, cx));
        }
    }

    pub(crate) fn resume_canvas_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.board.as_mut() else { return };
        if v.pending.is_some() || v.find.is_some() || v.read_only {
            return;
        }
        if v.deferred_find
            .as_ref()
            .is_some_and(|s| s.revision != v.data.file_revision())
        {
            v.deferred_find = None;
        }
        let Some(saved) = self.canvas_cache.take_find(v) else {
            return;
        };
        if v.data.file_revision() != saved.revision {
            return;
        }
        // Keep explicit destinations in focus. Only a new Ctrl+F or MCP open
        // should restore this query, even after another tab or window change.
        if saved.deferred || v.marked.is_some() || !v.mcp_idle() {
            v.defer_find(saved);
        } else {
            self.open_canvas_find(Some(saved), w, cx);
        }
    }

    fn open_canvas_find(
        &mut self,
        saved: Option<SavedFind>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = self
            .board
            .as_mut()
            .filter(|v| v.viewport_ready() && v.external.is_none() && !v.options_open)
        else {
            return;
        };
        if let Some(f) = &v.find {
            f.input.update(cx, |field, cx| field.focus(w, cx));
            return;
        }
        let hint = self
            .appearance
            .language
            .text("Найти на холсте", "Find in Canvas");
        let query = saved.as_ref().map(|s| s.query.clone()).unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(hint)
                .default_value(query.clone())
        });
        let events = cx.subscribe(&input, |s, q, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && s.board
                    .as_ref()
                    .and_then(|v| v.find.as_ref())
                    .is_some_and(|f| f.input == q && f.query != q.read(cx).value())
            {
                s.scan_canvas(cx);
            }
        });
        v.find = Some(Find {
            after: None,
            replacement: None,
            anchor: None,
            reveal: Default::default(),
            layout: Default::default(),
            input: input.clone(),
            _subscription: events,
            fields: if saved.is_some() {
                Arc::default()
            } else {
                Arc::new(v.find_fields(None))
            },
            selection: None,
            missing_selection: false,
            query,
            sensitive: false,
            whole: false,
            scope: Scope::All,
            list: false,
            results: Default::default(),
            index: 0,
            pending: false,
            generation: Arc::new(()),
            serial: 0,
        });
        if let Some(saved) = saved {
            let f = v.find.as_mut().unwrap();
            f.scope = saved.scope;
            f.whole = saved.whole;
            f.sensitive = saved.sensitive;
            f.list = saved.list;
            f.selection = saved.selection;
            f.anchor = saved.anchor;
            f.index = saved.index;
            Self::scan_view(v, true, cx);
        } else {
            input.update(cx, |field, cx| field.focus(w, cx));
            cx.notify();
        }
    }

    fn scope_canvas_find(&mut self, enabled: bool) -> Result<(), &'static str> {
        let v = self.board.as_mut().ok_or("Canvas closed")?;
        let selection = if enabled {
            Some(SearchSelection::capture(v).ok_or("Select cards or an edge first")?)
        } else {
            None
        };
        let fields = v.find_fields(selection.as_ref());
        let f = v.find.as_mut().ok_or("Open search first")?;
        f.fields = Arc::new(fields);
        f.selection = selection;
        f.missing_selection = false;
        Ok(())
    }

    fn scan_canvas(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = self.board.as_mut() {
            Self::scan_view(v, false, cx);
        }
    }

    pub(super) fn scan_view(v: &mut View, refresh: bool, cx: &mut Context<Self>) {
        if refresh {
            v.remember_hit();
        }
        let selection = v.find.as_ref().and_then(|f| f.selection.as_ref());
        let missing = refresh && selection.is_some_and(|s| !s.current(v));
        let snapshot = refresh.then(|| {
            if missing {
                Arc::default()
            } else {
                Arc::new(v.find_fields(selection))
            }
        });
        let Some(f) = &mut v.find else { return };
        if let Some(fields) = snapshot {
            f.fields = fields;
            f.missing_selection = missing;
        }
        if f.query != f.input.read(cx).value() {
            f.replacement = None;
        }
        if !refresh || f.query != f.input.read(cx).value() {
            f.anchor = None;
            f.after = None;
        }
        let previous = if refresh { f.index } else { 0 };
        f.serial = f.serial.wrapping_add(1);
        f.generation = Arc::new(());
        f.results = Results::default();
        f.reveal.set(false);
        f.layout.set(None);
        f.query = f.input.read(cx).value();
        f.index = 0;
        v.marked = None;
        v.excerpt = None;
        f.results.invalid = f.missing_selection || f.query.len() > 4096;
        f.pending = !f.query.is_empty() && !f.results.invalid;
        cx.notify();
        if !f.pending {
            return;
        }
        let id = Arc::downgrade(&f.generation);
        let alive = id.clone();
        let fields = f.fields.clone();
        let query = f.query.clone();
        let (sensitive, whole, scope) = (f.sensitive, f.whole, f.scope);
        let task = cx
            .background_executor()
            .spawn(async move { scan(&fields, &query, sensitive, whole, scope, alive) });
        cx.spawn(async move |this, cx| {
            let mut results = task.await;
            let _ = this.update(cx, |s, cx| {
                let same = |f: &Find| id.ptr_eq(&Arc::downgrade(&f.generation));
                let active = s
                    .board
                    .as_ref()
                    .and_then(|v| v.find.as_ref())
                    .is_some_and(same);
                let Some(view) = s
                    .watched_boards()
                    .find(|v| v.find.as_ref().is_some_and(same))
                else {
                    return;
                };
                for &index in &results.edges {
                    if let Some(e) = view.data.edges.get(index) {
                        for id in [&e.from_node, &e.to_node] {
                            if let Some(&node) = view.data.index.get(id) {
                                results.endpoints.insert(node);
                            }
                        }
                    }
                }
                let Some(f) = &mut view.find else { return };
                f.pending = false;
                f.index = previous.min(results.hits.len().saturating_sub(1));
                f.results = results;
                if refresh && !view.advance_replacement() {
                    view.restore_hit();
                } else if active {
                    s.reveal_local_match(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reveal_local_match(&mut self, cx: &mut Context<Self>) {
        let Some(v) = self
            .board
            .as_mut()
            .filter(|v| v.viewport_ready() && v.external.is_none())
        else {
            return;
        };
        if !v.mark_hit() {
            return;
        }
        v.reveal_preview_hit();
        let bounds = v.bounds.clone();
        self.center_canvas_match(&bounds, cx);
    }

    fn canvas_find_action(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.board.as_mut() else { return };
        let Some(f) = &mut v.find else { return };
        if f.input.read(cx).is_composing() {
            return;
        }
        let n = f.results.hits.len();
        match op {
            Op::Close => {
                v.find = None;
                v.marked = None;
                v.excerpt = None;
                self.view_focus.focus(w, cx);
                cx.notify();
                return;
            }
            Op::List => {
                f.serial = f.serial.wrapping_add(1);
                f.list = !f.list;
                cx.notify();
                return;
            }
            Op::ReplaceCurrent | Op::ReplaceAll => {
                let index = matches!(op, Op::ReplaceCurrent).then_some(f.index);
                let _ = self.start_canvas_replacement(index, w, cx);
                return;
            }
            Op::Selection | Op::RefreshSelection => {
                let enabled = matches!(op, Op::RefreshSelection) || f.selection.is_none();
                if self.scope_canvas_find(enabled).is_ok() {
                    self.scan_canvas(cx);
                }
                return;
            }
            Op::Scope => {
                f.scope = Scope::ITEMS[(f.scope.index() + 1) % Scope::ITEMS.len()].0;
                self.scan_canvas(cx);
                return;
            }
            Op::Page(forward) if n > 0 && f.list => {
                let start = f.index / PAGE * PAGE;
                f.index = if forward {
                    if start + PAGE < n { start + PAGE } else { 0 }
                } else if start == 0 {
                    (n - 1) / PAGE * PAGE
                } else {
                    start - PAGE
                };
            }
            Op::Case | Op::Whole => {
                if matches!(op, Op::Case) {
                    f.sensitive = !f.sensitive;
                } else {
                    f.whole = !f.whole;
                }
                self.scan_canvas(cx);
                return;
            }
            Op::Reveal if n > 0 => {}
            Op::Next if n > 0 => f.index = (f.index + 1) % n,
            Op::Previous if n > 0 => f.index = (f.index + n - 1) % n,
            Op::Select(index) if index < n => {
                f.index = index;
                f.list = false;
            }
            _ => return,
        }
        f.serial = f.serial.wrapping_add(1);
        self.reveal_local_match(cx);
        cx.notify();
    }

    pub(super) fn canvas_find_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(v) = self.board.as_ref() else {
            return false;
        };
        let k = &e.keystroke;
        let f = v.find.as_ref();
        let focused = f.is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(w));
        if !focused && !self.view_focus.is_focused(w) {
            return false;
        }
        if focused && f.is_some_and(|f| f.input.read(cx).is_composing()) {
            return true;
        }
        if !v.viewport_ready() || v.options_open || self.mcp_dialog_open() || self.jump_busy(cx) {
            return focused;
        }
        if let Some(f) = f
            && crate::field_history::field_history_key(&f.input, e, w, cx)
        {
            if f.query != f.input.read(cx).value() {
                self.scan_canvas(cx);
            }
            return true;
        }
        if focused
            && k.key == "enter"
            && crate::hotkeys::primary(k.modifiers)
            && !k.modifiers.shift
            && !k.modifiers.alt
        {
            w.prevent_default();
            cx.stop_propagation();
            if !e.is_held
                && v.marked_source().is_some()
                && f.is_some_and(|f| {
                    !f.pending && f.query == f.input.read(cx).value() && !f.results.hits.is_empty()
                })
            {
                self.edit_marked_source(w, cx);
            }
            return true;
        }
        if focused
            && hotkeys::chord(k).is_some_and(|key| match self.resolve_shortcut(&key) {
                Some(Cmd::FindInNote(true)) => true,
                None => key == "Ctrl+H",
                _ => false,
            })
        {
            w.prevent_default();
            cx.stop_propagation();
            if !e.is_held {
                self.canvas_find_action(Op::ReplaceCurrent, w, cx);
            }
            return true;
        }
        let open = hotkeys::chord(k).is_some_and(|key| match self.resolve_shortcut(&key) {
            Some(Cmd::FindInNote(false)) => true,
            None => key == "Ctrl+F",
            _ => false,
        });
        let op = if open {
            None
        } else if f.is_some() && k.key == "escape" {
            Some(if f.is_some_and(|f| f.list) {
                Op::List
            } else {
                Op::Close
            })
        } else if focused
            && k.modifiers.alt
            && !k.modifiers.control
            && !k.modifiers.platform
            && !k.modifiers.shift
            && k.key == "down"
        {
            if e.is_held {
                cx.stop_propagation();
                w.prevent_default();
                return true;
            }
            Some(Op::List)
        } else if focused
            && k.key == "enter"
            && k.modifiers.alt
            && !k.modifiers.shift
            && !k.modifiers.control
            && !k.modifiers.platform
        {
            Some(Op::Reveal)
        } else if focused
            && f.is_some_and(|f| f.list)
            && !k.modifiers.shift
            && !k.modifiers.platform
            && !k.modifiers.control
            && !k.modifiers.alt
            && matches!(k.key.as_str(), "pageup" | "pagedown" | "up" | "down")
        {
            Some(match k.key.as_str() {
                "up" => Op::Previous,
                "down" => Op::Next,
                _ => Op::Page(k.key == "pagedown"),
            })
        } else if f.is_some() && (k.key == "f3" || (focused && k.key == "enter")) {
            Some(if k.modifiers.shift {
                Op::Previous
            } else {
                Op::Next
            })
        } else {
            return focused;
        };
        w.prevent_default();
        cx.stop_propagation();
        if let Some(op) = op {
            self.canvas_find_action(op, w, cx);
        } else if !e.is_held {
            self.start_canvas_find(w, cx);
        }
        true
    }

    pub(super) fn canvas_find_bar(&self, view: &View, cx: &Context<Self>) -> AnyElement {
        let Some(f) = &view.find else {
            return div().into_any_element();
        };
        let n = f.results.hits.len();
        let lang = self.appearance.language;
        let caption = if f.pending {
            "…".into()
        } else if f.missing_selection {
            lang.text("Выделение изменилось", "Selection changed")
                .into()
        } else if f.results.invalid {
            lang.text("Слишком длинный запрос", "Query too long").into()
        } else if f.query.is_empty() {
            String::new()
        } else if n == 0 {
            "0 / 0".into()
        } else {
            format!(
                "{} / {n}{}",
                f.index + 1,
                if f.results.truncated { "+" } else { "" }
            )
        };
        let hint = lang.text(
            "Показать текущее совпадение · Alt+Enter",
            "Reveal current match · Alt+Enter",
        );
        let counter = div().text_sm().px_1().whitespace_nowrap().child(caption);
        let counter = if n > 0 && !f.pending && view.mcp_idle() {
            let input = f.input.clone();
            let serial = f.serial;
            counter
                .id("canvas-find-current")
                .role(Role::Button)
                .aria_label(hint)
                .cursor_pointer()
                .rounded_sm()
                .hover(|d| d.bg(rgba(0x88888848)))
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
                .on_mouse_down(MouseButton::Left, |_, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |s, _, w, cx| {
                    cx.stop_propagation();
                    if s.board
                        .as_ref()
                        .filter(|v| v.mcp_idle())
                        .and_then(|v| v.find.as_ref())
                        .is_some_and(|f| {
                            f.input == input
                                && f.serial == serial
                                && f.query == input.read(cx).value()
                        })
                    {
                        s.canvas_find_action(Op::Reveal, w, cx);
                    }
                }))
                .into_any_element()
        } else {
            counter.into_any_element()
        };
        let mut bar = div()
            .id("canvas-find")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(48.))
            .occlude()
            .bg(self.panel())
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .overflow_x_scroll()
            .child(div().flex_1().min_w(px(95.)).child(Input::new(&f.input)))
            .child(counter);
        for (i, (name, hint, op)) in [
            (
                lang.text(
                    Scope::ITEMS[f.scope.index()].2,
                    ["All", "Text", "Paths", "Preview", "URL", "Groups", "Edges"][f.scope.index()],
                ),
                lang.text("Сменить область поиска", "Change search scope"),
                Op::Scope,
            ),
            (
                lang.text("Выделение", "Selection"),
                if f.selection.is_some() {
                    lang.text("Снять ограничение по выделению", "Remove selection filter")
                } else {
                    lang.text(
                        "Искать только в выбранных объектах",
                        "Search only selected objects",
                    )
                },
                Op::Selection,
            ),
            (
                "↻",
                lang.text("Использовать текущее выделение", "Use current selection"),
                Op::RefreshSelection,
            ),
            (
                lang.text("Заменить…", "Replace…"),
                lang.text(
                    "Проверить замену текущего совпадения",
                    "Review replacing the current match",
                ),
                Op::ReplaceCurrent,
            ),
            (
                lang.text("Заменить всё…", "Replace all…"),
                lang.text(
                    "Проверить замену всех совпадений",
                    "Review replacing all matches",
                ),
                Op::ReplaceAll,
            ),
            ("Aa", lang.text("Учитывать регистр", "Match case"), Op::Case),
            (
                "☰",
                lang.text("Список совпадений · Alt+↓", "Show matches · Alt+↓"),
                Op::List,
            ),
            (
                lang.text("Сл", "W"),
                lang.text("Слово целиком", "Whole word"),
                Op::Whole,
            ),
            (
                "↑",
                lang.text(
                    "Предыдущее совпадение · Shift+Enter",
                    "Previous match · Shift+Enter",
                ),
                Op::Previous,
            ),
            (
                "↓",
                lang.text("Следующее совпадение · Enter", "Next match · Enter"),
                Op::Next,
            ),
            (
                "×",
                lang.text("Закрыть поиск · Esc", "Close search · Esc"),
                Op::Close,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if matches!(op, Op::ReplaceAll | Op::ReplaceCurrent) && (view.read_only || n == 0) {
                continue;
            }
            let blocked = match op {
                Op::ReplaceAll => !view.can_replace_hits(cx),
                Op::ReplaceCurrent => !view.can_replace_current(cx),
                _ => false,
            };
            let hint = if blocked && matches!(op, Op::ReplaceCurrent) {
                lang.text(
                    "Выберите совпадение в тексте карточки, названии группы или подписи связи",
                    "Choose a text card, group name or edge label match",
                )
            } else if blocked {
                lang.text(
                    "Сузьте поиск до полного списка текстов и подписей",
                    "Narrow search to complete text and label results",
                )
            } else {
                hint
            };
            let selected = view.selected_node.is_some()
                || view.selected_edge.is_some()
                || !view.multi.is_empty();
            if (matches!(op, Op::Selection) && f.selection.is_none() && !selected)
                || (matches!(op, Op::RefreshSelection) && (f.selection.is_none() || !selected))
            {
                continue;
            }
            let name = match (&f.selection, op) {
                (Some(scope), Op::Selection) => {
                    format!("{name} · {}", scope.nodes.len() + scope.edges.len())
                }
                _ => name.to_owned(),
            };
            let input = f.input.clone();
            let serial = f.serial;
            bar = bar.child(
                div()
                    .id(("canvas-find-action", i))
                    .role(Role::Button)
                    .aria_label(hint)
                    .when(blocked, |d| d.opacity(0.45))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(
                        matches!(op, Op::Case) && f.sensitive
                            || matches!(op, Op::Selection) && f.selection.is_some()
                            || matches!(op, Op::Whole) && f.whole
                            || matches!(op, Op::List) && f.list
                            || matches!(op, Op::Scope) && f.scope != Scope::All,
                        |d| d.bg(self.selected()),
                    )
                    .hover(|d| d.bg(rgba(0x88888848)))
                    .child(name)
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if !blocked
                            && s.board
                                .as_ref()
                                .and_then(|v| v.find.as_ref())
                                .is_some_and(|f| f.input == input && f.serial == serial)
                        {
                            s.canvas_find_action(op, w, cx);
                        }
                    })),
            );
        }
        if f.list && n > 0 {
            return div()
                .absolute()
                .inset_0()
                .child(bar)
                .child(self.canvas_match_list(view, f, cx))
                .into_any_element();
        }
        bar.into_any_element()
    }

    pub(crate) fn mcp_canvas_find(
        &mut self,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if !self.workspace.canvas
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
        {
            return Err("Workspace busy");
        }
        let v = self
            .board
            .as_ref()
            .filter(|v| {
                v.viewport_ready()
                    && !v.options_open
                    && v.external.is_none()
                    && a["path"] == v.path
                    && a["revision"] == v.data.file_revision()
            })
            .ok_or("Focus the current Canvas")?;
        if a["token"] != v.find_state(w, cx)["token"]
            || v.find.as_ref().is_some_and(|f| {
                f.input.read(cx).is_composing() || f.query != f.input.read(cx).value()
            })
        {
            return Err("Refresh desktop_canvas find state");
        }
        let op = a["operation"].as_str().ok_or("Expected operation")?;
        if op == "startReplaceCurrent" {
            mcp_session::check_parameters(a, &["index"])?;
            let index = a["index"].as_u64().ok_or("Supply find.current as index")? as usize;
            self.start_canvas_replacement(Some(index), w, cx)?;
            return Ok(json!({"draftOpened":true,"written":false,"index":index}));
        }
        if op == "startReplaceAll" {
            mcp_session::check_parameters(a, &["expectedCount"])?;
            let f = v.find.as_ref().ok_or("Open search first")?;
            if a["expectedCount"].as_u64() != Some(f.results.hits.len() as u64) {
                return Err("Supply expectedCount equal to the full match count");
            }
            self.start_canvas_replacement(None, w, cx)?;
            return Ok(json!({"draftOpened":true,"written":false}));
        }
        if matches!(op, "focus" | "replaceSelection" | "undoInput" | "redoInput") {
            let input = &v.find.as_ref().ok_or("Open search first")?.input;
            if op == "focus" {
                mcp_session::check_parameters(a, &["anchor", "head"])?;
                crate::mcp_find::focus_field(input, a, w, cx)?;
            } else {
                use crate::field_history::{FieldEdit, Limit};
                mcp_session::check_parameters(
                    a,
                    if op == "replaceSelection" {
                        &["text"]
                    } else {
                        &[]
                    },
                )?;
                let edit = match op {
                    "undoInput" => FieldEdit::Undo,
                    "redoInput" => FieldEdit::Redo,
                    _ => FieldEdit::Replace(
                        a["text"]
                            .as_str()
                            .filter(|s| s.len() <= 4096 && !s.contains(['\n', '\r', '\0']))
                            .ok_or("Supply one line up to 4096 UTF-8 bytes")?
                            .to_owned(),
                    ),
                };
                edit.apply(input, Limit::VaultSearchBytes, w, cx)?;
                if v.find
                    .as_ref()
                    .is_some_and(|f| f.query != input.read(cx).value())
                {
                    self.scan_canvas(cx);
                }
            }
        } else if matches!(op, "captureSelection" | "clearSelectionScope") {
            mcp_session::check_parameters(a, &[])?;
            let f = v.find.as_ref().ok_or("Open search first")?;
            if op == "clearSelectionScope" && f.selection.is_none() {
                return Err("Selection filter is already off");
            }
            self.scope_canvas_find(op == "captureSelection")?;
            self.scan_canvas(cx);
        } else if op == "set" {
            mcp_session::check_parameters(
                a,
                &[
                    "query",
                    "caseSensitive",
                    "wholeWord",
                    "scope",
                    "selectionOnly",
                ],
            )?;
            let selection = a
                .get("selectionOnly")
                .map(|v| v.as_bool().ok_or("Expected selectionOnly boolean"))
                .transpose()?;
            if selection == Some(true) && SearchSelection::capture(v).is_none() {
                return Err("Select cards or an edge first");
            }
            let query = a["query"].as_str().ok_or("Supply query")?;
            if query.len() > 4096 || query.contains(['\n', '\r', '\0']) {
                return Err("Expected one line up to 4096 UTF-8 bytes");
            }
            let scope = a
                .get("scope")
                .map(|key| {
                    Scope::ITEMS
                        .iter()
                        .find(|item| key == item.1)
                        .map(|item| item.0)
                        .ok_or("Unknown search scope")
                })
                .transpose()?;
            // An explicit new query on a closed bar starts with default filters.
            // Only "open" opts into a previously deferred search.
            if v.find.is_none() {
                let _ = self.canvas_cache.take_find(v);
                self.board.as_mut().unwrap().deferred_find = None;
                self.open_canvas_find(None, w, cx);
            } else {
                self.start_canvas_find(w, cx);
            }
            if let Some(enabled) = selection {
                self.scope_canvas_find(enabled)?;
            }
            let f = self
                .board
                .as_mut()
                .and_then(|v| v.find.as_mut())
                .ok_or("Search unavailable")?;
            f.scope = scope.unwrap_or(f.scope);
            f.sensitive = a["caseSensitive"].as_bool().unwrap_or(f.sensitive);
            f.whole = a["wholeWord"].as_bool().unwrap_or(f.whole);
            if f.input.read(cx).value().as_ref() != query {
                f.input
                    .update(cx, |field, cx| field.replace_all(query.to_owned(), w, cx));
            }
            self.scan_canvas(cx);
        } else {
            mcp_session::check_parameters(a, if op == "select" { &["index"] } else { &[] })?;
            if matches!(op, "selectNodes" | "selectEndpoints") {
                let kind = if op == "selectNodes" {
                    SelectionKind::Nodes
                } else {
                    SelectionKind::Endpoints
                };
                let count = self.select_canvas_matches(kind, w, cx)?;
                return Ok(
                    json!({"find":self.board.as_ref().ok_or("Canvas closed")?.find_state(w, cx),"selectedNodes":count}),
                );
            }
            if op == "open" {
                self.start_canvas_find(w, cx);
            } else {
                let f = v.find.as_ref().ok_or("Open search first")?;
                let action = match op {
                    "close" => Op::Close,
                    "toggleList" => Op::List,
                    "nextPage" | "previousPage" if !f.list => {
                        return Err("Open the match list first");
                    }
                    _ if f.pending => return Err("Search pending"),
                    _ if f.results.hits.is_empty() => return Err("No matches"),
                    "select" => Op::Select(
                        a["index"]
                            .as_u64()
                            .map(|n| n as usize)
                            .filter(|i| *i < f.results.hits.len())
                            .ok_or("Unknown result index")?,
                    ),
                    "nextPage" => Op::Page(true),
                    "previousPage" => Op::Page(false),
                    "reveal" => Op::Reveal,
                    "next" => Op::Next,
                    "previous" => Op::Previous,
                    _ => return Err("Unknown find operation"),
                };
                self.canvas_find_action(action, w, cx);
            }
        }
        Ok(json!({"find":self.board.as_ref().ok_or("Canvas closed")?.find_state(w, cx)}))
    }
}

impl View {
    pub(super) fn find_page(
        &self,
        a: &Value,
        offset: usize,
        w: &Window,
        cx: &App,
    ) -> chekakobs_mcp::Reply {
        let f = self
            .find
            .as_ref()
            .filter(|f| !f.pending)
            .ok_or("Wait for an active, completed search")?;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        if let Some(kind) = a.get("findObjects") {
            if kind == "scopeNodes" || kind == "scopeEdges" {
                let scope = f.selection.as_ref().ok_or("Enable selectionOnly first")?;
                let edges = kind == "scopeEdges";
                let ids = if edges { &scope.edges } else { &scope.nodes };
                let records = ids.iter().skip(offset).take(limit).map(|id| {
                    let present = if edges {
                        self.data.edges.iter().any(|e| e.id == *id)
                    } else {
                        self.data.index.contains_key(id)
                    };
                    json!({"id":id,"present":present})
                });
                let (items, next) = mcp_session::record_page(a, offset, ids.len(), records)?;
                return Ok(
                    json!({"path":self.path,"revision":self.data.file_revision(),"find":self.find_state(w, cx),
                    "collection":"findObjects","findObjects":kind,"total":ids.len(),"items":items,"nextOffset":next}),
                );
            }
            let edges = kind == "edges";
            let indices = match kind.as_str() {
                Some("nodes") => &f.results.nodes,
                Some("endpoints") => &f.results.endpoints,
                Some("edges") => &f.results.edges,
                _ => return Err("Expected nodes, edges or endpoints"),
            };
            let total = indices.len();
            let records = indices.iter().skip(offset).take(limit).map(|&index| {
                if edges {
                    let e = &self.data.edges[index];
                    json!({"id":e.id, "fromNode":e.from_node, "toNode":e.to_node,
                        "selected":self.selected_edge == Some(index)})
                } else {
                    json!({"id":self.data.nodes[index].id, "layer":index+1,
                        "findMatch":self.find_hit(false,index),"findEndpoint":self.find_endpoint(index),
                        "selected":self.selected_node == Some(index) || self.multi.contains(&index)})
                }
            });
            let (items, next) = mcp_session::record_page(a, offset, total, records)?;
            return Ok(
                json!({"path":self.path,"revision":self.data.file_revision(),"find":self.find_state(w, cx),
                "collection":"findObjects","findObjects":kind,"total":total,"items":items,"nextOffset":next}),
            );
        }
        let total = f.results.hits.len();
        let mut cached = None;
        let (items, next) = mcp_session::record_page(
            a,
            offset,
            total,
            (offset..total.min(offset + limit)).map(|i| self.match_json(i, &mut cached)),
        )?;
        Ok(
            json!({"path":self.path,"revision":self.data.file_revision(),"find":self.find_state(w, cx),"collection":"matches","items":items,"nextOffset":next}),
        )
    }
}
