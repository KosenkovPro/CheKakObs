use super::*;
use gpui_component::input::{Input, InputEvent, InputState};
use std::ops::Range;

pub(super) struct Find {
    input: Entity<InputState>,
    _subscription: Subscription,
    back: Option<FocusHandle>,
    query: String,
    sensitive: bool,
    whole: bool,
    invalid: bool,
    hits: Vec<(u32, u32)>,
    index: usize,
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Open,
    Next,
    Previous,
    Case,
    Whole,
    Select,
    Close,
}

impl Find {
    pub(super) fn current(&self) -> Option<Range<usize>> {
        let &(a, b) = self.hits.get(self.index)?;
        Some(a as usize..b as usize)
    }
    pub(super) fn highlights(&self) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> + '_ {
        // Keep shaping bounded even for a repeated character on a multi-MB page.
        let start = self
            .index
            .saturating_sub(512)
            .min(self.hits.len().saturating_sub(1024));
        self.hits
            .iter()
            .skip(start)
            .take(1024)
            .enumerate()
            .map(move |(i, &(a, b))| {
                (
                    a as usize..b as usize,
                    reading::find::match_style(start + i == self.index),
                )
            })
    }
    pub(super) fn state(&self) -> serde_json::Value {
        serde_json::json!({"query":self.query.chars().take(4096).collect::<String>(),"caseSensitive":self.sensitive,
            "wholeWord":self.whole,"invalid":self.invalid,"count":self.hits.len(),"range":self.current(),
            "current":(!self.hits.is_empty()).then_some(self.index+1)})
    }
    fn compile(&mut self, text: &str) {
        self.index = 0;
        self.hits.clear();
        self.invalid = false;
        if self.query.is_empty() {
            return;
        }
        if self.query.len() > 4096 {
            self.invalid = true;
            return;
        }
        let Ok(re) = regex::RegexBuilder::new(&regex::escape(&self.query))
            .case_insensitive(!self.sensitive)
            .build()
        else {
            self.invalid = true;
            return;
        };
        self.hits.extend(
            reading::find::literal_matches(&re, text, self.whole)
                .map(|m| (m.start() as u32, m.end() as u32)),
        );
    }
}

impl Page {
    fn open_find(
        &mut self,
        desk: WeakEntity<Desk>,
        lang: vault::UiLanguage,
        w: &mut Window,
        cx: &mut App,
    ) {
        if self.find.is_some() {
            return;
        }
        let key = Rc::downgrade(&self.life);
        let input = cx.new(|cx| {
            InputState::new(w, cx).placeholder(lang.text("Найти на странице", "Find on page"))
        });
        let subscription = cx.subscribe(&input, move |q, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let _ = desk.update(cx, |d, cx| {
                let Some(i) = d.web.locate(&key) else { return };
                let p = &mut d.web.items[i];
                let Some(f) = p.find.as_mut().filter(|f| f.input == q) else {
                    return;
                };
                let query = q.read(cx).value().to_string();
                if f.query == query {
                    return;
                }
                f.query = query;
                f.compile(p.text.as_deref().unwrap_or_default());
                p.nav.pending.set(f.current().map(|r| r.start));
                cx.notify();
            });
        });
        self.find = Some(Find {
            input,
            _subscription: subscription,
            back: w.focused(cx),
            query: String::new(),
            sensitive: false,
            whole: false,
            invalid: false,
            hits: Vec::new(),
            index: 0,
        });
    }

    pub(super) fn find_action(
        &mut self,
        action: Action,
        options: Option<(&str, bool, bool)>,
        desk: WeakEntity<Desk>,
        lang: vault::UiLanguage,
        w: &mut Window,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        if self.text.is_none() {
            return Err("Open the reader first");
        }
        if matches!(action, Action::Open) {
            self.open_find(desk, lang, w, cx);
        }
        let seed = self
            .selected()
            .and_then(|r| self.text.as_ref()?.get(r))
            .filter(|s| s.len() <= 4096 && !s.contains(['\n', '\r']));
        let f = self.find.as_mut().ok_or("Open find first")?;
        if f.input.read(cx).is_composing() {
            return Err("Finish IME composition first");
        }
        let n = f.hits.len();
        match action {
            Action::Open => {
                let mut query = seed;
                if let Some((q, sensitive, whole)) = options {
                    query = Some(q);
                    f.sensitive = sensitive;
                    f.whole = whole;
                }
                if let Some(q) = query {
                    f.query = q.to_owned();
                    f.input.update(cx, |i, cx| i.set_value(q.to_owned(), w, cx));
                    f.compile(self.text.as_deref().unwrap_or_default());
                }
            }
            Action::Close => {
                if let Some(back) = &f.back {
                    back.focus(w, cx);
                }
                self.find = None;
                self.nav.pending.set(None);
                return Ok(());
            }
            Action::Case | Action::Whole => {
                if matches!(action, Action::Case) {
                    f.sensitive = !f.sensitive;
                } else {
                    f.whole = !f.whole;
                }
                f.compile(self.text.as_deref().unwrap_or_default());
            }
            Action::Next | Action::Previous if n > 0 => {
                f.index = (f.index
                    + if matches!(action, Action::Next) {
                        1
                    } else {
                        n - 1
                    })
                    % n;
            }
            Action::Select => {
                let r = f.current().ok_or("No match")?;
                if let Some(back) = &f.back {
                    back.focus(w, cx);
                }
                self.nav.pending.set(Some(r.start));
                return self.select(r.start, r.end);
            }
            _ => return Err("No match"),
        }
        self.nav.pending.set(f.current().map(|r| r.start));
        f.input.update(cx, |i, cx| {
            i.focus(w, cx);
            if matches!(action, Action::Open) {
                i.select_all(w, cx);
            }
        });
        Ok(())
    }

    pub(super) fn find_bar(
        &self,
        desk: WeakEntity<Desk>,
        lang: vault::UiLanguage,
        caption: String,
    ) -> Div {
        let key = Rc::downgrade(&self.life);
        let generation = self.generation;
        let button =
            |id: usize, label: &'static str, hint: &'static str, action: Action, active: bool| {
                let key = key.clone();
                let desk = desk.clone();
                div()
                    .id(("web-find", id))
                    .role(Role::Button)
                    .aria_label(hint)
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(active, |d| d.bg(rgba(0x9980ff65)))
                    .hover(|d| d.bg(rgba(0x88888830)))
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
                    .child(label)
                    .on_click(move |_, w, cx| {
                        let _ = desk.update(cx, |d, cx| {
                            let Some(i) = d.web.locate(&key) else { return };
                            let page = &mut d.web.items[i];
                            if page.generation != generation || !page.presented.get() {
                                return;
                            }
                            let _ = page.find_action(action, None, cx.weak_entity(), lang, w, cx);
                            cx.notify();
                        });
                    })
            };
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .text_sm();
        let Some(f) = &self.find else {
            return bar
                .child(div().flex_1().min_w_0().text_xs().truncate().child(caption))
                .child(button(
                    0,
                    lang.text("Найти", "Find"),
                    lang.text("Найти на странице", "Find on page"),
                    Action::Open,
                    false,
                ));
        };
        let count = if f.invalid {
            lang.text("Длинный запрос", "Query too long").to_owned()
        } else {
            format!(
                "{} / {}",
                if f.hits.is_empty() { 0 } else { f.index + 1 },
                f.hits.len()
            )
        };
        bar.child(div().flex_1().min_w_0().child(Input::new(&f.input)))
            .child(div().text_xs().child(count))
            .child(button(
                1,
                "Aa",
                lang.text("Учитывать регистр", "Match case"),
                Action::Case,
                f.sensitive,
            ))
            .child(button(
                2,
                "[ab]",
                lang.text("Слово целиком", "Whole word"),
                Action::Whole,
                f.whole,
            ))
            .child(button(
                3,
                "↑",
                lang.text("Предыдущее", "Previous match"),
                Action::Previous,
                false,
            ))
            .child(button(
                4,
                "↓",
                lang.text("Следующее", "Next match"),
                Action::Next,
                false,
            ))
            .when(!f.hits.is_empty(), |d| {
                d.child(button(
                    5,
                    lang.text("Выделить", "Select"),
                    lang.text("Выделить совпадение", "Select match"),
                    Action::Select,
                    false,
                ))
            })
            .child(button(
                6,
                "×",
                lang.text("Закрыть поиск", "Close find"),
                Action::Close,
                false,
            ))
    }
}

impl Page {
    pub(super) fn can_find_page(&self) -> bool {
        #[cfg(unix)]
        if self.visual.extracting || (self.visual.active() && !self.visual.ready) {
            return false;
        }
        self.video.is_none()
            && self.loaded
            && !self.suspended
            && !self.opening
            && !self.reader_pending
            && (self.text.is_some() || self.browser.is_some())
    }

    // WebView2 and WebKit return text asynchronously. Never focus a different page
    // after a navigation, a tab switch, or a move between windows.
    pub(super) fn focus_find_after_read(&self, host: AnyWindowHandle, cx: &mut Context<Desk>) {
        let key = Rc::downgrade(&self.life);
        let generation = self.generation;
        let desk = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = host.update(cx, |_, w, cx| {
                let _ = desk.update(cx, |d, cx| {
                    let Some(i) = d.web.locate(&key) else { return };
                    let page = &d.web.items[i];
                    if page.generation != generation
                        || !page.reader_visible()
                        || page.host.unwrap_or(d.settings_owner) != host
                        || (page.host.is_none() && d.web.active != Some(i))
                        || d.mcp_dialog_open()
                        || d.jump_busy(cx)
                    {
                        return;
                    }
                    d.open_web_find_field(i, w, cx);
                });
            });
        });
    }
}

impl Desk {
    pub(super) fn web_find_chord(&self, chord: &str) -> bool {
        match self.resolve_shortcut(chord) {
            Some(Cmd::FindInNote(false)) => true,
            None => chord == "Ctrl+F" && self.shortcut_free(chord),
            _ => false,
        }
    }

    pub(crate) fn active_web_find_page(&self) -> Option<usize> {
        let i = self.web.active?;
        let p = self.web.items.get(i)?;
        (self.workspace.web && p.host.is_none() && p.can_find_page()).then_some(i)
    }

    pub(crate) fn start_web_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.active_web_find_page() {
            self.page_op(i, Op::Find, w, cx);
        }
    }

    pub(super) fn open_web_find_field(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let page = &mut self.web.items[i];
        if !page.can_find_page() || page.text.is_none() {
            return;
        }
        #[cfg(unix)]
        if page.visual.active() {
            // A new visual session may have opened since capture completed.
            return;
        }
        let owner = cx.weak_entity();
        let lang = self.appearance.language;
        if let Some(host) = page.host.filter(|h| *h != w.window_handle()) {
            let _ = host.update(cx, |_, child, cx| {
                page.find_action(Action::Open, None, owner, lang, child, cx)
            });
        } else {
            if page.host.is_none() && page.find.is_none() {
                self.view_focus.focus(w, cx);
            }
            let _ = page.find_action(Action::Open, None, owner, lang, w, cx);
        }
        cx.notify();
    }

    pub(crate) fn web_find_key(
        &mut self,
        i: usize,
        e: &KeyDownEvent,
        reader_focus: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let p = &self.web.items[i];
        if !p.can_find_page() {
            return false;
        }
        let focused = p
            .find
            .as_ref()
            .is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(w));
        if !focused && !reader_focus {
            return false;
        }
        if focused
            && p.find
                .as_ref()
                .is_some_and(|f| f.input.read(cx).is_composing())
        {
            return true;
        }
        let k = &e.keystroke;
        let open = hotkeys::chord(k).is_some_and(|chord| self.web_find_chord(&chord));
        if !p.reader_visible() && !open {
            return false;
        }
        let action = if open {
            Action::Open
        } else if p.find.is_some() {
            match k.key.as_str() {
                "escape" => Action::Close,
                "enter" if focused && crate::hotkeys::primary(k.modifiers) => Action::Select,
                "enter" if focused => {
                    if k.modifiers.shift {
                        Action::Previous
                    } else {
                        Action::Next
                    }
                }
                "f3" => {
                    if k.modifiers.shift {
                        Action::Previous
                    } else {
                        Action::Next
                    }
                }
                _ => return focused,
            }
        } else {
            return false;
        };
        cx.stop_propagation();
        w.prevent_default();
        if !e.is_held || matches!(action, Action::Next | Action::Previous) {
            if open {
                self.page_op(i, Op::Find, w, cx);
                return true;
            }
            let _ = self.web.items[i].find_action(
                action,
                None,
                cx.weak_entity(),
                self.appearance.language,
                w,
                cx,
            );
            cx.notify();
        }
        true
    }
}
