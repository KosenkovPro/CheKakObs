use super::*;
use std::cell::Cell;
use std::ops::Range;

// Count only runs the reader actually draws. Recounting while rendering keeps
// folds, embedded notes and asynchronously replaced pages in sync.
pub(crate) struct Find {
    pub owner: EntityId,
    input: Entity<InputState>,
    _subscription: Subscription,
    back: FocusHandle,
    pattern: Option<regex::Regex>,
    sensitive: bool,
    invalid: bool,
    selected: Cell<usize>,
    count: Cell<usize>,
    target: Cell<Option<(TextLayout, Range<usize>)>>,
    reveal: Cell<bool>,
    scroll: Viewport,
}

pub(crate) trait Host: Sized + 'static {
    fn find_slot(&mut self) -> &mut Option<Find>;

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
            Op::Case => {
                f.sensitive = !f.sensitive;
                f.compile(cx);
                f.input.update(cx, |i, cx| i.focus(w, cx));
            }
            Op::Step(forward) if n > 0 => {
                f.selected
                    .set((f.selected.get() + if forward { 1 } else { n - 1 }) % n);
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
                count,
                current
            ])
            .to_string(),
        );
        if name == "desktop_find" {
            return Ok(
                json!({"path":path,"token":token,"mode":"reading","query":query,"caseSensitive":f.sensitive,"total":count,"current":current,"invalid":f.invalid,"replaceable":false}),
            );
        }
        let op = crate::mcp_find::action(a, path, &token)?;
        match op {
            "search" => {
                if a.get("wholeWord").is_some() {
                    return Err("Whole-word mode requires an editor");
                }
                let text = crate::mcp_find::query(a)?;
                f.sensitive = a["caseSensitive"].as_bool().unwrap_or(f.sensitive);
                f.input
                    .update(cx, |field, cx| field.set_value(text.to_owned(), w, cx));
                f.compile(cx);
                cx.notify();
            }
            "close" => self.find_action(Op::Dismiss, w, cx),
            "next" | "previous" if count > 0 => self.find_action(Op::Step(op == "next"), w, cx),
            "next" | "previous" => return Err("No matches in the rendered page"),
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
        self.target.set(None);
        self.selected.set(0);
        self.count.set(0);
        self.reveal.set(true);
    }
    pub fn begin(&self) {
        self.count.set(0);
    }
    pub fn marks(&self, text: &str, layout: &TextLayout) -> Vec<(Range<usize>, HighlightStyle)> {
        let Some(pattern) = &self.pattern else {
            return vec![];
        };
        pattern
            .find_iter(text)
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
    pub fn wrap<T: Host>(&self, page: Stateful<Div>, cx: &Context<T>) -> AnyElement {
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
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .py_1()
            .text_sm()
            .child(div().flex_1().min_w_0().child(Input::new(&self.input)))
            .child(label)
            .when(stale && n > 0, |bar| {
                let owner = cx.weak_entity();
                bar.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, w, _| {
                            w.on_next_frame(move |_, cx| {
                                let _ = owner.update(cx, |_, cx| cx.notify());
                            });
                        },
                    )
                    .absolute(),
                )
            });
        for (i, (text, hint, op)) in [
            ("Aa", "Учитывать регистр", Op::Case),
            ("↑", "Предыдущее совпадение · Shift+Enter", Op::Step(false)),
            ("↓", "Следующее совпадение · Enter", Op::Step(true)),
            ("×", "Закрыть поиск · Esc", Op::Dismiss),
        ]
        .into_iter()
        .enumerate()
        {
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
                    .when(i == 0 && self.sensitive, |d| d.bg(rgba(0x9980ff65)))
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
