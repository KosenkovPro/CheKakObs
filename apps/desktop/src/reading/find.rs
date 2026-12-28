use super::*;
use std::cell::Cell;
use std::ops::Range;
mod jump;
mod properties;
mod results;
mod transfer;
pub(crate) use transfer::Transfer;

pub(crate) fn match_style(current: bool) -> HighlightStyle {
    HighlightStyle {
        background_color: Some(rgb(if current { 0xff9638 } else { 0xffe682 }).into()),
        color: Some(rgb(0x261e10).into()),
        ..Default::default()
    }
}

// Count rendered runs in document order. For collapsed rows count the same
// text slices without creating any hidden elements or loading attachments.
pub(crate) struct Find {
    pub owner: EntityId,
    route: std::rc::Rc<Cell<EntityId>>,
    transfer: transfer::Positions,
    results: results::Index,
    shown: Cell<Option<(usize, usize, usize)>>,
    input: Entity<InputState>,
    _subscription: Subscription,
    back: FocusHandle,
    pattern: Option<regex::Regex>,
    sensitive: bool,
    whole: bool,
    hidden: Cell<Option<usize>>,
    properties: properties::Properties,
    awaiting_frame: Cell<bool>,
    generation: Cell<usize>,
    page_identity: std::cell::RefCell<std::sync::Weak<vault::ReadingSources>>,
    page_number: Cell<u64>,
    version: Arc<()>,
    invalid: bool,
    selected: Cell<usize>,
    count: Cell<usize>,
    target: Cell<Option<(TextLayout, Range<usize>)>>,
    reveal: Cell<bool>,
    scroll: Viewport,
}

pub(crate) trait Host: Sized + 'static {
    fn find_slot(&mut self, owner: EntityId) -> &mut Option<Find>;
    fn find_content(&self, owner: EntityId) -> Option<(&Find, &[vault::ReadingLine])>;
    fn select_find_hit(&mut self, owner: EntityId, cx: &App) -> Result<(), &'static str>;
    fn select_current(
        &mut self,
        owner: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        self.select_find_hit(owner, cx)?;
        self.find_action(owner, Op::Dismiss, w, cx);
        Ok(())
    }
    fn key_owner(&self, w: &Window, cx: &App) -> Option<EntityId>;
    fn reveal_match(
        &mut self,
        owner: EntityId,
        generation: &std::sync::Weak<vault::ReadingSources>,
        index: usize,
    ) -> bool;

    fn start_find(
        &mut self,
        owner: EntityId,
        scroll: Viewport,
        back: FocusHandle,
        lang: vault::UiLanguage,
        seed: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(f) = self.find_slot(owner).as_mut() {
            if f.input.read(cx).is_composing() {
                return;
            }
            if f.owner == owner {
                f.focus_query(seed, w, cx);
                cx.notify();
                return;
            }
        }
        self.install_find(owner, scroll, back, lang, None, w, cx);
        if let Some(f) = self.find_slot(owner) {
            f.focus_query(seed, w, cx);
        }
        cx.notify();
    }

    fn install_find(
        &mut self,
        owner: EntityId,
        scroll: Viewport,
        back: FocusHandle,
        lang: vault::UiLanguage,
        saved: Option<&vault::ReadingSearch>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = saved.map(|s| s.query.clone()).unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(query)
                .placeholder(lang.text("Найти в заметке", "Find in note"))
        });
        let route = std::rc::Rc::new(Cell::new(owner));
        let current = route.clone();
        let events = cx.subscribe(
            &input,
            move |s, q, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change)
                    && let Some(f) = s.find_slot(current.get()).as_mut().filter(|f| f.input == q)
                {
                    f.compile(cx);
                    cx.notify();
                }
            },
        );
        *self.find_slot(owner) = Some(Find {
            owner,
            route,
            transfer: Default::default(),
            results: Default::default(),
            shown: Cell::new(None),
            input: input.clone(),
            _subscription: events,
            back,
            scroll,
            sensitive: false,
            whole: false,
            hidden: Cell::new(None),
            properties: Default::default(),
            awaiting_frame: Cell::new(false),
            generation: Cell::new(0),
            page_identity: Default::default(),
            page_number: Cell::new(0),
            version: Arc::new(()),
            invalid: false,
            pattern: None,
            selected: Cell::new(0),
            count: Cell::new(0),
            target: Cell::new(None),
            reveal: Cell::new(false),
        });
        if let Some(saved) = saved
            && let Some(f) = self.find_slot(owner)
        {
            f.sensitive = saved.sensitive;
            f.whole = saved.whole;
            f.compile(cx);
            f.selected.set(saved.selected);
            // The layout already restores scroll anchors. Do not jump or expand folds.
            f.reveal.set(false);
        }
    }

    fn find_action(&mut self, owner: EntityId, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.find_slot(owner) else {
            return;
        };
        if f.input.read(cx).is_composing() {
            return;
        }
        let n = f.count.get();
        match op {
            Op::Dismiss => {
                f.back.focus(w, cx);
                *self.find_slot(owner) = None;
            }
            Op::Case | Op::Whole => {
                if matches!(op, Op::Whole) {
                    f.whole = !f.whole;
                } else {
                    f.sensitive = !f.sensitive;
                }
                f.compile(cx);
                f.input.update(cx, |i, cx| i.focus(w, cx));
            }
            Op::Step(_) | Op::Reveal | Op::Jump(_) if n > 0 => {
                if let Op::Jump(index) = op {
                    if index >= n || f.awaiting_frame.get() {
                        return;
                    }
                    f.selected.set(index);
                }
                if let Op::Step(forward) = op {
                    f.selected
                        .set((f.selected.get() + if forward { 1 } else { n - 1 }) % n);
                }
                f.awaiting_frame.set(true);
                f.version = Arc::new(());
                f.reveal.set(true);
                f.input.update(cx, |i, cx| i.focus(w, cx));
            }
            _ => return,
        }
        cx.notify();
    }

    fn mcp_reading_find(
        &mut self,
        owner: EntityId,
        path: &str,
        generation: Option<usize>,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use serde_json::json;
        let f = self
            .find_slot(owner)
            .as_mut()
            .filter(|f| f.owner == owner)
            .ok_or("Open find-in-note first")?;
        if f.input.read(cx).is_composing() {
            return Err("Finish IME composition first");
        }
        let query = f.input.read(cx).value().to_string();
        let count = f.count.get();
        let pending = generation != Some(f.generation.get())
            || f.awaiting_frame.get()
            || (count > 0 && f.reveal.get());
        let current = (count > 0).then(|| f.selected.get() + 1);
        let property = if pending {
            None
        } else {
            f.properties.describe()
        };
        let body = if pending { None } else { f.transfer.describe() };
        let property_count = f.properties.count.get();
        let hidden = f.hidden.get().is_some() || f.properties.hidden();
        let token = crate::mcp_session::digest_hex(
            &json!([
                format!(
                    "{owner:?}/{:?}/{:?}",
                    w.window_handle().window_id(),
                    f.input.entity_id()
                ),
                path,
                a.get("view"),
                query,
                f.sensitive,
                f.whole,
                f.hidden.get(),
                property,
                body,
                property_count,
                hidden,
                pending,
                generation,
                f.generation.get(),
                f.page_number.get(),
                f.properties.signature.get(),
                f.results.signature(),
                count,
                current
            ])
            .to_string(),
        );
        if name == "desktop_find" {
            let offset = a["offset"].as_u64().unwrap_or(0) as usize;
            if offset > count || ((offset != 0 || a.get("token").is_some()) && a["token"] != token)
            {
                return Err("Refresh desktop_find and use the same token for pagination");
            }
            let mut reply = json!({"path":path,"token":token,"mode":"reading","query":query,"caseSensitive":f.sensitive,"wholeWord":f.whole,"hidden":hidden,"propertyMatch":property,"bodyMatch":body,"propertyTotal":property_count,"pending":pending,"total":count,"current":current,"invalid":f.invalid,"replaceable":false,"items":[],"nextOffset":null});
            if !pending {
                let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
                let end = (offset + limit).min(count);
                let (panel, rows) = self.find_content(owner).ok_or("Reading page unavailable")?;
                let items = panel
                    .items(rows, offset..end)
                    .ok_or("Reading layout changed. Refresh desktop_find")?;
                let next = offset + items.len();
                reply["items"] = serde_json::Value::Array(items);
                reply["nextOffset"] = json!((next < count).then_some(next));
            }
            return Ok(reply);
        }
        let op = crate::mcp_find::action(a, path, &token)?;
        match op {
            "search" => {
                let text = crate::mcp_find::query(a)?;
                f.whole = a["wholeWord"].as_bool().unwrap_or(f.whole);
                f.sensitive = a["caseSensitive"].as_bool().unwrap_or(f.sensitive);
                f.input
                    .update(cx, |field, cx| field.set_value(text.to_owned(), w, cx));
                f.compile(cx);
                cx.notify();
            }
            "close" => self.find_action(owner, Op::Dismiss, w, cx),
            "next" | "previous" | "reveal" | "goTo" | "selectCurrent" if pending => {
                return Err("Wait for reading layout and refresh desktop_find");
            }
            "selectCurrent" => {
                self.select_current(owner, w, cx)?;
                return Ok(json!({"selected":1,"primaryMatch":current}));
            }
            "goTo" => {
                let index = crate::mcp_find::match_index(a, count)?;
                self.find_action(owner, Op::Jump(index), w, cx);
            }
            "reveal" if count > 0 => self.find_action(owner, Op::Reveal, w, cx),
            "next" | "previous" if count > 0 => {
                self.find_action(owner, Op::Step(op == "next"), w, cx)
            }
            "next" | "previous" | "reveal" => return Err("No matches in the rendered page"),
            _ => return Err("Switch to an editor to select or replace matches"),
        }
        Ok(json!({"dispatched":true}))
    }

    fn find_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(owner) = self.key_owner(w, cx) else {
            return false;
        };
        let Some(f) = self.find_slot(owner).as_ref().filter(|f| f.owner == owner) else {
            return false;
        };
        let k = &e.keystroke;
        let focused = f.input.read(cx).focus_handle(cx).is_focused(w);
        if !focused && k.key != "f3" {
            return false;
        }
        if f.input.read(cx).is_composing() {
            return true;
        }
        let op = match k.key.as_str() {
            "escape" => Op::Dismiss,
            "enter" | "f3" => Op::Step(!k.modifiers.shift),
            "f" if k.modifiers.control && !k.modifiers.shift => return true,
            _ => return focused,
        };
        cx.stop_propagation();
        w.prevent_default();
        if !e.is_held || matches!(op, Op::Step(_)) {
            self.find_action(owner, op, w, cx);
        }
        true
    }
}
#[derive(Clone, Copy)]
pub(crate) enum Op {
    Step(bool),
    Jump(usize),
    Case,
    Whole,
    Reveal,
    Dismiss,
}

impl Find {
    // When the active group changes, the same search field moves between
    // a mirror and a tab. Drop frame callbacks tied to the previous viewport.
    pub(crate) fn rebind(mut self, owner: EntityId, scroll: Viewport, back: FocusHandle) -> Self {
        self.owner = owner;
        self.route.set(owner);
        self.scroll = scroll;
        self.back = back;
        self.version = Arc::new(());
        self.target.set(None);
        self.hidden.set(None);
        self.properties = Default::default();
        self.generation.set(0);
        self.awaiting_frame.set(true);
        self
    }

    fn focus_query(&mut self, seed: Option<String>, w: &mut Window, cx: &mut App) {
        let changed = seed.filter(|value| self.input.read(cx).value().as_str() != value.as_str());
        let compile = changed.is_some();
        self.input.update(cx, |field, cx| {
            if let Some(value) = changed {
                field.set_value(value, w, cx);
            }
            field.focus(w, cx);
            field.select_all(w, cx);
        });
        if compile {
            self.compile(cx);
        }
    }

    pub(crate) fn snapshot(&self, cx: &App) -> Option<vault::ReadingSearch> {
        if self.composing(cx) || self.invalid {
            return None;
        }
        let saved = vault::ReadingSearch {
            query: self.input.read(cx).value().to_string(),
            sensitive: self.sensitive,
            whole: self.whole,
            selected: self.selected.get(),
        };
        saved.valid().then_some(saved)
    }

    pub(crate) fn on_page(&self, sources: &Arc<vault::ReadingSources>) -> bool {
        self.generation.get() == Arc::as_ptr(sources) as usize
    }

    pub(crate) fn visible_hit(&self, cx: &App) -> Result<(usize, usize, usize), &'static str> {
        if self.composing(cx)
            || self.awaiting_frame.get()
            || self.reveal.get()
            || cx.has_active_drag()
        {
            return Err("Finish input and wait for reading layout");
        }
        if self.properties.current_hit() {
            return Err("Select a body match. Properties use desktop_reading_properties");
        }
        self.shown.get().ok_or("Reveal a body match first")
    }

    pub(crate) fn composing(&self, cx: &App) -> bool {
        self.input.read(cx).is_composing()
    }

    fn compile(&mut self, cx: &App) {
        let query = self.input.read(cx).value();
        self.transfer = Default::default();
        self.results.begin();
        self.shown.set(None);
        self.pattern = if query.is_empty() {
            None
        } else {
            regex::RegexBuilder::new(&regex::escape(&query))
                .case_insensitive(!self.sensitive)
                .build()
                .ok()
        };
        self.invalid = !query.is_empty() && self.pattern.is_none();
        self.version = Arc::new(());
        self.hidden.set(None);
        self.properties = Default::default();
        self.awaiting_frame.set(self.pattern.is_some());
        self.target.set(None);
        self.selected.set(0);
        self.count.set(0);
        self.reveal.set(true);
    }
    pub(crate) fn invalidate_layout(&self) {
        self.awaiting_frame.set(true);
    }

    pub fn begin(&self) {
        self.results.begin();
        self.shown.set(None);
        self.transfer.begin();
        self.count.set(0);
        self.hidden.set(None);
        self.properties.begin();
    }

    fn matches<'a>(
        &self,
        pattern: &'a regex::Regex,
        text: &'a str,
    ) -> impl Iterator<Item = regex::Match<'a>> + 'a + use<'a> {
        literal_matches(pattern, text, self.whole)
    }

    fn count_hidden_run(&self, index: usize, line: &vault::ReadingLine, range: Range<usize>) {
        let Some(pattern) = &self.pattern else {
            return;
        };
        let mut count = self.count.get();
        for (ordinal, m) in self.matches(pattern, &line.text[range.clone()]).enumerate() {
            if ordinal % 128 == 0 {
                self.results.record(count, range.clone(), m.start(), true);
            }
            let selected = count == self.selected.get();
            if selected {
                self.hidden.set(Some(index));
            }
            self.transfer.record(
                line,
                range.start + m.start()..range.start + m.end(),
                count,
                selected,
            );
            count += 1;
        }
        self.count.set(count);
    }

    pub(crate) fn hidden_row(
        &self,
        index: usize,
        line: &vault::ReadingLine,
        d: &Desk,
        window: bool,
    ) {
        if self.pattern.is_none()
            || line.media.is_some()
            || line.pdf.is_some()
            || line.picture.is_some()
        {
            return;
        }
        let flow = |range: Range<usize>| {
            let mut start = range.start;
            for (r, span) in line
                .spans
                .iter()
                .skip(line.spans.partition_point(|(r, _)| r.end <= start))
                .take_while(|(r, _)| r.start < range.end)
            {
                if r.start < start || r.end > range.end || r.is_empty() {
                    continue;
                }
                match span {
                    vault::Inline::Picture(_) => {}
                    vault::Inline::Formula(key) if !window || d.figures.ready(key) => {}
                    _ => continue,
                }
                if r.start > start {
                    self.count_hidden_run(index, line, start..r.start);
                }
                start = r.end;
            }
            if start < range.end {
                self.count_hidden_run(index, line, start..range.end);
            }
        };
        if let Some(table) = &line.table {
            for cell in &table.cells {
                flow(cell.clone());
            }
        } else if !window && line.code.is_some() {
            self.count_hidden_run(index, line, 0..line.text.len());
        } else if !line.layout.rule {
            let start = if line.task.is_some() {
                "☐  ".len()
            } else {
                line.layout.prefix_bytes
            };
            flow(start..line.text.len());
        }
    }
    pub fn marks(
        &self,
        line: &vault::ReadingLine,
        range: Range<usize>,
        layout: &TextLayout,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let Some(pattern) = &self.pattern else {
            return vec![];
        };
        self.matches(pattern, &line.text[range.clone()])
            .enumerate()
            .map(|(ordinal, m)| {
                let index = self.count.get();
                if ordinal % 128 == 0 {
                    self.results.record(index, range.clone(), m.start(), false);
                }
                self.count.set(index + 1);
                let current = index == self.selected.get();
                self.transfer.record(
                    line,
                    range.start + m.start()..range.start + m.end(),
                    index,
                    current,
                );
                if current {
                    self.shown.set(Some((
                        self.results.row.get(),
                        range.start + m.start(),
                        range.start + m.end(),
                    )));
                }
                if current && self.reveal.replace(false) {
                    self.target.set(Some((layout.clone(), m.range())));
                }
                (m.range(), match_style(current))
            })
            .collect()
    }
    pub fn wrap<T: Host>(
        &self,
        page: Stateful<Div>,
        sources: &Arc<vault::ReadingSources>,
        blocks: &code::Blocks,
        desk: &Desk,
        ready: bool,
        cx: &Context<T>,
    ) -> AnyElement {
        let lang = desk.appearance.language;
        self.awaiting_frame.set(!ready);
        // Keep the previous allocation identifiable until the next render.
        // A recycled address must not make an older pagination token valid.
        let identity = Arc::downgrade(sources);
        if !self.page_identity.borrow().ptr_eq(&identity) {
            self.page_identity.replace(identity);
            self.page_number.set(self.page_number.get().wrapping_add(1));
        }
        self.generation.set(Arc::as_ptr(sources) as usize);
        let n = self.count.get();
        let mapped = self.transfer.finish(self, ready);
        let stale = ready && self.selected.get() >= n && self.selected.get() != 0;
        if mapped {
            self.awaiting_frame.set(true);
            self.reveal.set(true);
        } else if stale {
            self.selected.set(n.saturating_sub(1));
            self.reveal.set(true);
        }
        let label = if self.invalid {
            lang.text("Длинный запрос", "Query too long").to_owned()
        } else if !ready {
            "…".into()
        } else if n == 0 {
            "0 / 0".into()
        } else {
            format!("{} / {}", self.selected.get() + 1, n)
        };
        let pending = self
            .hidden
            .get()
            .filter(|_| ready && self.reveal.get() && !stale && !mapped);
        let unwrapped_hit = self.shown.get().is_some_and(|(row, _, _)| blocks.horizontal(row).is_some());
        let mut bar = div()
            .id(("reading-find", self.input.entity_id()))
            .flex()
            .flex_wrap()
            .flex_none()
            .items_center()
            .gap_1()
            .py_1()
            .text_sm()
            .child(div().flex_1().min_w(px(95.)).child(Input::new(&self.input)))
            .child(self.match_counter(label, lang, sources, cx))
            .when(mapped || (stale && n > 0) || pending.is_some(), |bar| {
                let owner = cx.weak_entity();
                let generation = Arc::downgrade(sources);
                let version = Arc::downgrade(&self.version);
                let id = self.owner;
                bar.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, w, _| {
                            w.on_next_frame(move |_, cx| {
                                let _ = owner.update(cx, |s, cx| {
                                    let Some(f) = s.find_slot(id).as_ref() else {
                                        return;
                                    };
                                    if f.owner != id || !version.ptr_eq(&Arc::downgrade(&f.version))
                                    {
                                        return;
                                    }
                                    if let Some(index) = pending {
                                        if !f.reveal.get()
                                            || f.hidden.get() != Some(index)
                                            || !s.reveal_match(id, &generation, index)
                                        {
                                            return;
                                        }
                                    }
                                    cx.notify();
                                });
                            });
                        },
                    )
                    .absolute(),
                )
            });
        for (i, (text, hint, op)) in [
            ("Aa", lang.text("Учитывать регистр", "Match case"), Op::Case),
            (
                "ab",
                lang.text("Только целые слова", "Match whole words"),
                Op::Whole,
            ),
            (
                "▸",
                if unwrapped_hit {
                    lang.text("Показать совпадение в коде", "Reveal match in code")
                } else {
                    lang.text("Показать скрытое совпадение", "Reveal hidden match")
                },
                Op::Reveal,
            ),
            (
                "↑",
                lang.text(
                    "Предыдущее совпадение · Shift+Enter",
                    "Previous match · Shift+Enter",
                ),
                Op::Step(false),
            ),
            (
                "↓",
                lang.text("Следующее совпадение · Enter", "Next match · Enter"),
                Op::Step(true),
            ),
            (
                "×",
                lang.text("Закрыть поиск · Esc", "Close find · Esc"),
                Op::Dismiss,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if matches!(op, Op::Reveal)
                && ((!unwrapped_hit && self.hidden.get().is_none() && !self.properties.hidden()) || pending.is_some())
            {
                continue;
            }
            let input = self.input.clone();
            let id = self.owner;
            bar = bar.child(
                div()
                    .id(("reader-find", i))
                    .role(Role::Button)
                    .aria_label(hint)
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(
                        matches!(op, Op::Case) && self.sensitive
                            || matches!(op, Op::Whole) && self.whole,
                        |d| d.bg(desk.accent().opacity(0.35)),
                    )
                    .hover(|d| d.bg(rgba(0x88888848)))
                    .child(text)
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.find_slot(id).as_ref().is_some_and(|f| f.input == input) {
                            s.find_action(id, op, w, cx)
                        }
                    })),
            );
        }
        let content = div()
            .flex()
            .flex_col()
            .size_full()
            .child(bar)
            .child(page.flex_1().min_h_0());
        // The text and scroll bounds are in window coordinates only after
        // prepaint. This wrapper leaves the viewport's own anchor hook intact.
        let Some((layout, range)) = self.target.take() else {
            return content.into_any_element();
        };
        let scroll = self.scroll.clone();
        let blocks = blocks.clone();
        let hit = self.shown.get();
        let pending = Cell::new(true);
        content
            .on_children_prepainted(move |_, w, _| {
                if !pending.replace(false) {
                    return;
                }
                let bounds = scroll.bounds();
                let Some(start) = layout.position_for_index(range.start) else {
                    return;
                };
                let height = layout.line_height();
                if bounds.size.height <= px(0.) || height <= px(0.) {
                    return;
                }
                let end = layout.position_for_index(range.end).unwrap_or(start);
                // Horizontal motion is independent of vertical visibility.
                if let Some((row, _, _)) = hit {
                    let origin = layout.bounds().left();
                    if blocks.reveal(row, start.x - origin, end.x - origin) {
                        w.on_next_frame(|w, _| w.refresh());
                    }
                }
                let bottom = end.y + height;
                let mut offset = scroll.offset();
                let visible = bounds.size.height;
                let span = bottom - start.y;
                if start.y >= bounds.top()
                    && (bottom <= bounds.bottom()
                        || (span > visible && start.y + height <= bounds.bottom()))
                {
                    return;
                }
                // Keep some context above a short match. An oversized selection
                // starts at the top so its first line always remains visible.
                let padding = ((visible - span).max(px(0.)) * 0.5).min(visible * 0.33);
                let y = (offset.y + bounds.top() + padding - start.y)
                    .clamp(-scroll.max_offset().y, px(0.));
                if (offset.y - y).abs() > px(0.5) {
                    offset.y = y;
                    scroll.set_offset(offset);
                    w.on_next_frame(|w, _| w.refresh());
                }
            })
            .into_any_element()
    }
}

impl Host for Desk {
    fn select_find_hit(&mut self, owner: EntityId, cx: &App) -> Result<(), &'static str> {
        let (panel, rows) = self
            .find_content(owner)
            .ok_or("Reading panel unavailable")?;
        let hidden = self.selection_hidden(rows);
        let hit = panel.visible_hit(cx)?;
        let generation = panel.generation.get();
        let scroll = panel.scroll.clone();
        let (selection, rows, embeds) = if let Some(target) = self.split_find_target(owner) {
            let p = target.pane_mut(self).ok_or("Reading pane unavailable")?;
            (&mut p.selection, &p.page, &p.embeds)
        } else {
            (&mut self.reader_selection, &self.page, &self.embeds)
        };
        if generation != Arc::as_ptr(&embeds.sources) as usize || embeds.draft_render.is_some() {
            return Err("Wait for reading layout");
        }
        selection.select_hit(&embeds.sources, rows, &hidden, &scroll, hit)
    }
    fn find_content(&self, owner: EntityId) -> Option<(&Find, &[vault::ReadingLine])> {
        if let Some((_, p)) = self
            .split_readers()
            .find(|(_, p)| p.mirror.entity_id() == owner)
        {
            return Some((
                p.reader_find.as_ref().filter(|f| f.owner == owner)?,
                &p.page,
            ));
        }
        Some((
            self.reader_find.as_ref().filter(|f| f.owner == owner)?,
            &self.page,
        ))
    }
    fn reveal_match(
        &mut self,
        owner: EntityId,
        generation: &std::sync::Weak<vault::ReadingSources>,
        index: usize,
    ) -> bool {
        if let Some(target) = self.split_find_target(owner)
            && let Some(pane) = target.pane_mut(self)
        {
            if !generation.ptr_eq(&Arc::downgrade(&pane.embeds.sources)) || index >= pane.page.len()
            {
                return false;
            }
            Self::reveal_reading_row(&mut pane.page, index);
            pane.scroll.remember_folds(&pane.page);
            return true;
        }
        if !self.preview()
            || self.special_view()
            || !self
                .visible_note()
                .is_some_and(|t| t.e.entity_id() == owner)
            || !generation.ptr_eq(&Arc::downgrade(&self.embeds.sources))
            || index >= self.page.len()
        {
            return false;
        }
        Self::reveal_reading_row(&mut self.page, index);
        self.tabs[self.active].reading_scroll.remember_folds(&self.page);
        true
    }
    fn find_slot(&mut self, owner: EntityId) -> &mut Option<Find> {
        if let Some(pane) = self
            .split
            .iter_mut()
            .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
            .find(|p| p.mirror.entity_id() == owner)
        {
            return &mut pane.reader_find;
        }
        &mut self.reader_find
    }

    fn key_owner(&self, w: &Window, cx: &App) -> Option<EntityId> {
        for (_, p) in self.split_readers() {
            if p.selection_focus.is_focused(w)
                || p.reader_find
                    .as_ref()
                    .is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(w))
            {
                return p.reader_find.as_ref().map(|f| f.owner);
            }
        }
        self.reader_find.as_ref().map(|f| f.owner)
    }
}
impl Desk {
    pub(crate) fn split_readers(&self) -> impl Iterator<Item = (PaneTarget, &groups::Pane)> {
        self.split
            .iter()
            .map(|p| (PaneTarget::Secondary, p))
            .chain(
                self.grid
                    .branches
                    .iter()
                    .map(|(_, p)| (PaneTarget::Branch(p.mirror.entity_id()), p)),
            )
            .filter(|(target, p)| {
                let row = if *target == PaneTarget::Secondary {
                    &self.main_links[1]
                } else {
                    &p.branch_links
                };
                p.state.reading
                    && p.state.selected_file.is_none()
                    && !p.state.empty_tabs.contains(&true)
                    && self.row_web(row).is_none()
                    && self.row_graph(row).is_none()
            })
    }

    pub(crate) fn split_find_target(&self, owner: EntityId) -> Option<PaneTarget> {
        self.split_readers()
            .find(|(_, p)| p.mirror.entity_id() == owner)
            .map(|(target, _)| target)
    }

    pub(super) fn pane_find(&self, target: PaneTarget) -> Option<&Find> {
        let id = if target == PaneTarget::Active {
            self.tabs.get(self.active)?.e.entity_id()
        } else {
            target.pane(self)?.mirror.entity_id()
        };
        let slot = match target.pane(self) {
            Some(p) => &p.reader_find,
            None => &self.reader_find,
        };
        slot.as_ref().filter(|f| f.owner == id)
    }

    pub(crate) fn start_split_find(
        &mut self,
        target: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = target.pane(self) else { return };
        let seed =
            p.selection
                .find_text(&p.embeds.sources, &p.page, &self.selection_hidden(&p.page));
        self.start_find(
            p.mirror.entity_id(),
            p.scroll.clone(),
            p.selection_focus.clone(),
            self.appearance.language,
            seed,
            w,
            cx,
        );
    }

    pub(crate) fn start_reader_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.visible_note()
            && self.preview()
            && !self.special_view()
        {
            self.start_find(
                t.e.entity_id(),
                t.reading_scroll.clone(),
                self.view_focus.clone(),
                self.appearance.language,
                self.reader_selection.find_text(
                    &self.embeds.sources,
                    &self.page,
                    &self.selection_hidden(&self.page),
                ),
                w,
                cx,
            );
        }
    }
}

// A rejected substring must not consume a later overlapping whole word.
pub(crate) fn literal_matches<'a>(
    pattern: &'a regex::Regex,
    text: &'a str,
    whole: bool,
) -> impl Iterator<Item = regex::Match<'a>> + 'a {
    literal_matches_from(pattern, text, whole, 0)
}

fn literal_matches_from<'a>(
    pattern: &'a regex::Regex,
    text: &'a str,
    whole: bool,
    mut at: usize,
) -> impl Iterator<Item = regex::Match<'a>> + 'a {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    std::iter::from_fn(move || {
        loop {
            let m = pattern.find_at(text, at)?;
            if m.is_empty() {
                return None;
            }
            if !whole
                || (!text[..m.start()].chars().next_back().is_some_and(word)
                    && !text[m.end()..].chars().next().is_some_and(word))
            {
                at = m.end();
                return Some(m);
            }
            at = m.start() + text[m.start()..].chars().next()?.len_utf8();
        }
    })
}
