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
            Self::All => true,
            Self::Text => field == "text",
            Self::Files => matches!(field, "file" | "subpath"),
            Self::Preview => field == "preview",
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
}

impl Field {
    fn excerpt(&self, range: &Range<usize>) -> search::Excerpt {
        let start = range.start.saturating_sub(180);
        let end = (range.end + 180).min(self.text.len());
        search::Excerpt {
            location: None,
            before: self.text[self.text.ceil_char_boundary(start)..range.start].to_owned(),
            matched: self.text[range.clone()].to_owned(),
            after: self.text[range.end..self.text.floor_char_boundary(end)].to_owned(),
        }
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
        let mut at = 0;
        while let Some(m) = regex.find_at(text, at) {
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

pub(super) struct Find {
    input: Entity<InputState>,
    _subscription: Subscription,
    fields: Arc<Vec<Field>>,
    query: SharedString,
    sensitive: bool,
    whole: bool,
    scope: Scope,
    list: bool,
    results: Results,
    index: usize,
    pending: bool,
    generation: Arc<()>,
    serial: u64,
}

#[derive(Clone, Copy)]
enum Op {
    Next,
    Previous,
    Case,
    Whole,
    Scope,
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

impl View {
    pub(super) fn find_endpoint(&self, index: usize) -> bool {
        self.find
            .as_ref()
            .is_some_and(|f| f.results.endpoints.contains(&index))
    }
    fn find_fields(&self) -> Vec<Field> {
        let mut fields = Vec::new();
        for (index, n) in self.data.nodes.iter().enumerate() {
            let mut add = |name, text: &str| {
                if !text.is_empty() {
                    fields.push(Field {
                        edge: false,
                        index,
                        name,
                        text: text.into(),
                    });
                }
            };
            match &n.kind {
                Kind::Text { text } => add("text", text),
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
            if let Some(label) = &e.label
                && !label.is_empty()
            {
                fields.push(Field {
                    edge: true,
                    index,
                    name: "label",
                    text: label.clone(),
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

    fn match_json(&self, i: usize) -> Value {
        let Some((field, hit, id)) = self.result(i) else {
            return Value::Null;
        };
        let span = &hit.span;
        let excerpt = field.excerpt(span);
        json!({"index":i,"id":id,"edge":field.edge,"field":field.name,"startByte":span.start,"endByte":span.end,
          "line":hit.position.map(|p| p.0),"column":hit.position.map(|p| p.1),
          "before":excerpt.before,"matched":excerpt.matched,"after":excerpt.after})
    }

    pub(super) fn find_state(&self) -> Value {
        let mut state = if let Some(f) = &self.find {
            json!({"open":true,"query":(f.query.len()<=4096).then_some(f.query.as_str()),"caseSensitive":f.sensitive,"wholeWord":f.whole,
            "scope":Scope::ITEMS[f.scope.index()].1,"listOpen":f.list,"pageSize":PAGE,
            "listOffset":(f.list && !f.results.hits.is_empty()).then_some(f.index / PAGE * PAGE),
            "matchedNodes":f.results.nodes.len(),"matchedEdges":f.results.edges.len(),
            "endpointNodes":f.results.endpoints.len(),
            "objects":f.results.edges.len()+f.results.nodes.len(),"pending":f.pending,"invalid":f.results.invalid,"total":f.results.hits.len(),"truncated":f.results.truncated,
            "current":(!f.results.hits.is_empty()).then_some(f.index)})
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
                self.find
                    .as_ref()
                    .map(|f| format!("{:?}/{}", f.input.entity_id(), f.serial)),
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
        if let Some(f) = &v.find {
            f.input.update(cx, |field, cx| field.focus(w, cx));
            return;
        }
        let hint = self
            .appearance
            .language
            .text("Найти на холсте", "Find in Canvas");
        let input = cx.new(|cx| InputState::new(w, cx).placeholder(hint));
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
            input: input.clone(),
            _subscription: events,
            fields: Arc::new(v.find_fields()),
            query: SharedString::default(),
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
        input.update(cx, |field, cx| field.focus(w, cx));
        cx.notify();
    }

    fn scan_canvas(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = self.board.as_mut() {
            Self::scan_view(v, false, cx);
        }
    }

    pub(super) fn scan_view(v: &mut View, refresh: bool, cx: &mut Context<Self>) {
        let snapshot = refresh.then(|| Arc::new(v.find_fields()));
        let Some(f) = &mut v.find else { return };
        if let Some(fields) = snapshot {
            f.fields = fields;
        }
        let previous = if refresh { f.index } else { 0 };
        f.serial = f.serial.wrapping_add(1);
        f.generation = Arc::new(());
        f.results = Results::default();
        f.query = f.input.read(cx).value();
        f.index = 0;
        v.marked = None;
        v.excerpt = None;
        f.results.invalid = f.query.len() > 4096;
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
                if active && !refresh {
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
        let Some(f) = &v.find else { return };
        let Some((field, hit, id)) = v.result(f.index) else {
            return;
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
        v.marked = Some(mark);
        v.excerpt = Some(excerpt);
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
        if focused
            && k.key == "enter"
            && (k.modifiers.control || k.modifiers.platform)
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
        let open =
            hotkeys::chord(k).is_some_and(|key| match self.resolve_shortcut(&key) {
                Some(Cmd::FindInNote(false)) => true,
                None => key == "Ctrl+F",
                _ => false,
            }) || (k.modifiers.platform && !k.modifiers.alt && !k.modifiers.shift && k.key == "f");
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
            .child(div().text_sm().px_1().whitespace_nowrap().child(caption));
        for (i, (name, hint, op)) in [
            (
                lang.text(
                    Scope::ITEMS[f.scope.index()].2,
                    ["All", "Text", "Paths", "Preview", "URL", "Groups", "Edges"][f.scope.index()],
                ),
                lang.text("Сменить область поиска", "Change search scope"),
                Op::Scope,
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
            let input = f.input.clone();
            let serial = f.serial;
            bar = bar.child(
                div()
                    .id(("canvas-find-action", i))
                    .role(Role::Button)
                    .aria_label(hint)
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(
                        matches!(op, Op::Case) && f.sensitive
                            || matches!(op, Op::Whole) && f.whole
                            || matches!(op, Op::List) && f.list
                            || matches!(op, Op::Scope) && f.scope != Scope::All,
                        |d| d.bg(self.selected()),
                    )
                    .hover(|d| d.bg(rgba(0x88888848)))
                    .child(name)
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.board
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
        if a["token"] != v.find_state()["token"]
            || v.find.as_ref().is_some_and(|f| {
                f.input.read(cx).is_composing() || f.query != f.input.read(cx).value()
            })
        {
            return Err("Refresh desktop_canvas find state");
        }
        let op = a["operation"].as_str().ok_or("Expected operation")?;
        if op == "set" {
            mcp_session::check_parameters(a, &["query", "caseSensitive", "wholeWord", "scope"])?;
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
            self.start_canvas_find(w, cx);
            let f = self
                .board
                .as_mut()
                .and_then(|v| v.find.as_mut())
                .ok_or("Search unavailable")?;
            f.scope = scope.unwrap_or(f.scope);
            f.sensitive = a["caseSensitive"].as_bool().unwrap_or(f.sensitive);
            f.whole = a["wholeWord"].as_bool().unwrap_or(f.whole);
            f.input
                .update(cx, |field, cx| field.set_value(query.to_owned(), w, cx));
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
                    json!({"find":self.board.as_ref().ok_or("Canvas closed")?.find_state(),"selectedNodes":count}),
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
                    "next" => Op::Next,
                    "previous" => Op::Previous,
                    _ => return Err("Unknown find operation"),
                };
                self.canvas_find_action(action, w, cx);
            }
        }
        Ok(json!({"find":self.board.as_ref().ok_or("Canvas closed")?.find_state()}))
    }
}

impl View {
    pub(super) fn find_page(&self, a: &Value, offset: usize) -> chekakobs_mcp::Reply {
        let f = self
            .find
            .as_ref()
            .filter(|f| !f.pending)
            .ok_or("Wait for an active, completed search")?;
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        if let Some(kind) = a.get("findObjects") {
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
                json!({"path":self.path,"revision":self.data.file_revision(),"find":self.find_state(),
                "collection":"findObjects","findObjects":kind,"total":total,"items":items,"nextOffset":next}),
            );
        }
        let total = f.results.hits.len();
        let (items, next) = mcp_session::record_page(
            a,
            offset,
            total,
            (offset..total.min(offset + limit)).map(|i| self.match_json(i)),
        )?;
        Ok(
            json!({"path":self.path,"revision":self.data.file_revision(),"find":self.find_state(),"collection":"matches","items":items,"nextOffset":next}),
        )
    }
}
