use super::*;
use std::cell::Cell;
use std::ops::Range;

// Count rendered runs in document order. For collapsed rows count the same
// text slices without creating any hidden elements or loading attachments.
pub(crate) struct Find {
    pub owner: EntityId,
    input: Entity<InputState>,
    _subscription: Subscription,
    back: FocusHandle,
    pattern: Option<regex::Regex>,
    sensitive: bool,
    whole: bool,
    hidden: Cell<Option<usize>>,
    awaiting_frame: Cell<bool>,
    generation: Cell<usize>,
    version: Arc<()>,
    invalid: bool,
    selected: Cell<usize>,
    count: Cell<usize>,
    target: Cell<Option<(TextLayout, Range<usize>)>>,
    reveal: Cell<bool>,
    scroll: Viewport,
}

pub(crate) trait Host: Sized + 'static {
    fn find_slot(&mut self) -> &mut Option<Find>;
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
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(f) = self.find_slot().as_ref().filter(|f| f.owner == owner) {
            f.input.update(cx, |input, cx| input.focus(w, cx));
            return;
        }
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Найти в заметке"));
        let events = cx.subscribe(
            &input,
            |s, q, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change)
                    && let Some(f) = s.find_slot().as_mut().filter(|f| f.input == q)
                {
                    f.compile(cx);
                    cx.notify();
                }
            },
        );
        *self.find_slot() = Some(Find {
            owner,
            input: input.clone(),
            _subscription: events,
            back,
            scroll,
            sensitive: false,
            whole: false,
            hidden: Cell::new(None),
            awaiting_frame: Cell::new(false),
            generation: Cell::new(0),
            version: Arc::new(()),
            invalid: false,
            pattern: None,
            selected: Cell::new(0),
            count: Cell::new(0),
            target: Cell::new(None),
            reveal: Cell::new(false),
        });
        input.update(cx, |i, cx| i.focus(w, cx));
        cx.notify();
    }

    fn find_action(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.find_slot() else { return };
        if f.input.read(cx).is_composing() {
            return;
        }
        let n = f.count.get();
        match op {
            Op::Dismiss => {
                f.back.focus(w, cx);
                *self.find_slot() = None;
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
            Op::Step(_) | Op::Reveal if n > 0 => {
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
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use serde_json::json;
        let f = self
            .find_slot()
            .as_mut()
            .filter(|f| f.owner == owner)
            .ok_or("Open find-in-note first")?;
        if f.input.read(cx).is_composing() {
            return Err("Finish IME composition first");
        }
        let query = f.input.read(cx).value().to_string();
        let count = f.count.get();
        let pending = f.awaiting_frame.get() || (count > 0 && f.reveal.get());
        let current = (count > 0).then(|| f.selected.get() + 1);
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
                pending,
                f.generation.get(),
                count,
                current
            ])
            .to_string(),
        );
        if name == "desktop_find" {
            return Ok(
                json!({"path":path,"token":token,"mode":"reading","query":query,"caseSensitive":f.sensitive,"wholeWord":f.whole,"hidden":f.hidden.get().is_some(),"pending":pending,"total":count,"current":current,"invalid":f.invalid,"replaceable":false}),
            );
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
            "close" => self.find_action(Op::Dismiss, w, cx),
            "next" | "previous" | "reveal" if pending => {
                return Err("Wait for reading layout and refresh desktop_find");
            }
            "reveal" if count > 0 => self.find_action(Op::Reveal, w, cx),
            "next" | "previous" if count > 0 => self.find_action(Op::Step(op == "next"), w, cx),
            "next" | "previous" | "reveal" => return Err("No matches in the rendered page"),
            _ => return Err("Switch to an editor to replace text"),
        }
        Ok(json!({"dispatched":true}))
    }

    fn find_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(f) = self.find_slot() else {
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
            self.find_action(op, w, cx);
        }
        true
    }
}
#[derive(Clone, Copy)]
pub(crate) enum Op {
    Step(bool),
    Case,
    Whole,
    Reveal,
    Dismiss,
}

impl Find {
    fn compile(&mut self, cx: &App) {
        let query = self.input.read(cx).value();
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
        self.awaiting_frame.set(self.pattern.is_some());
        self.target.set(None);
        self.selected.set(0);
        self.count.set(0);
        self.reveal.set(true);
    }
    pub fn begin(&self) {
        self.count.set(0);
        self.hidden.set(None);
    }

    fn accepts(&self, text: &str, range: Range<usize>) -> bool {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        !self.whole
            || (!text[..range.start].chars().next_back().is_some_and(word)
                && !text[range.end..].chars().next().is_some_and(word))
    }

    // A rejected substring must not consume a later overlapping whole word.
    fn matches<'a>(
        &'a self,
        pattern: &'a regex::Regex,
        text: &'a str,
    ) -> impl Iterator<Item = regex::Match<'a>> + 'a {
        let mut at = 0;
        std::iter::from_fn(move || {
            loop {
                let m = pattern.find_at(text, at)?;
                if self.accepts(text, m.range()) {
                    at = m.end();
                    return Some(m);
                }
                at = m.start() + text[m.start()..].chars().next()?.len_utf8();
            }
        })
    }

    fn count_hidden_run(&self, index: usize, text: &str) {
        let Some(pattern) = &self.pattern else {
            return;
        };
        let count = self.matches(pattern, text).count();
        let start = self.count.get();
        if (start..start + count).contains(&self.selected.get()) {
            self.hidden.set(Some(index));
        }
        self.count.set(start + count);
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
                    self.count_hidden_run(index, &line.text[start..r.start]);
                }
                start = r.end;
            }
            if start < range.end {
                self.count_hidden_run(index, &line.text[start..range.end]);
            }
        };
        if let Some(table) = &line.table {
            for cell in &table.cells {
                flow(cell.clone());
            }
        } else if !window && line.code.is_some() {
            self.count_hidden_run(index, &line.text);
        } else if window || !line.layout.rule {
            let start = if line.task.is_some() {
                "☐  ".len()
            } else if window {
                0
            } else {
                line.layout.prefix_bytes
            };
            flow(start..line.text.len());
        }
    }
    pub fn marks(&self, text: &str, layout: &TextLayout) -> Vec<(Range<usize>, HighlightStyle)> {
        let Some(pattern) = &self.pattern else {
            return vec![];
        };
        self.matches(pattern, text)
            .map(|m| {
                let index = self.count.get();
                self.count.set(index + 1);
                let current = index == self.selected.get();
                if current && self.reveal.replace(false) {
                    self.target.set(Some((layout.clone(), m.range())));
                }
                (
                    m.range(),
                    HighlightStyle {
                        background_color: Some(
                            rgb(if current { 0xff9638 } else { 0xffe682 }).into(),
                        ),
                        color: Some(rgb(0x261e10).into()),
                        ..Default::default()
                    },
                )
            })
            .collect()
    }
    pub fn wrap<T: Host>(
        &self,
        page: Stateful<Div>,
        sources: &Arc<vault::ReadingSources>,
        cx: &Context<T>,
    ) -> AnyElement {
        self.awaiting_frame.set(false);
        self.generation.set(Arc::as_ptr(sources) as usize);
        let n = self.count.get();
        let stale = self.selected.get() >= n && self.selected.get() != 0;
        if stale {
            self.selected.set(n.saturating_sub(1));
            self.reveal.set(true);
        }
        let label = if self.invalid {
            "Длинный запрос".to_owned()
        } else if n == 0 {
            "0 / 0".into()
        } else {
            format!("{} / {}", self.selected.get() + 1, n)
        };
        let pending = self.hidden.get().filter(|_| self.reveal.get() && !stale);
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .py_1()
            .text_sm()
            .child(div().flex_1().min_w_0().child(Input::new(&self.input)))
            .child(label)
            .when((stale && n > 0) || pending.is_some(), |bar| {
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
                                    let Some(f) = s.find_slot().as_ref() else {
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
            ("Aa", "Учитывать регистр", Op::Case),
            ("ab", "Только целые слова", Op::Whole),
            ("▸", "Показать скрытое совпадение", Op::Reveal),
            ("↑", "Предыдущее совпадение · Shift+Enter", Op::Step(false)),
            ("↓", "Следующее совпадение · Enter", Op::Step(true)),
            ("×", "Закрыть поиск · Esc", Op::Dismiss),
        ]
        .into_iter()
        .enumerate()
        {
            if matches!(op, Op::Reveal) && (self.hidden.get().is_none() || pending.is_some()) {
                continue;
            }
            let input = self.input.clone();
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
                        |d| d.bg(rgba(0x9980ff65)),
                    )
                    .hover(|d| d.bg(rgba(0x88888848)))
                    .child(text)
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.find_slot().as_ref().is_some_and(|f| f.input == input) {
                            s.find_action(op, w, cx)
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
    fn reveal_match(
        &mut self,
        owner: EntityId,
        generation: &std::sync::Weak<vault::ReadingSources>,
        index: usize,
    ) -> bool {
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
        true
    }
    fn find_slot(&mut self) -> &mut Option<Find> {
        &mut self.reader_find
    }
}
impl Desk {
    pub(crate) fn start_reader_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(t) = self.visible_note()
            && self.preview()
            && !self.special_view()
        {
            self.start_find(
                t.e.entity_id(),
                t.reading_scroll.clone(),
                self.view_focus.clone(),
                w,
                cx,
            );
        }
    }
}
