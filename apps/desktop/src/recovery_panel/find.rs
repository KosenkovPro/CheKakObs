use super::*;
use regex::{Regex, RegexBuilder};
use std::ops::Range;

// Index dense hits by stride and sparse hits by distance. Navigation can
// then restart at an exact match without rescanning a large unmatched gap.
const STRIDE: usize = 256;

struct Matches {
    pattern: Regex,
    offsets: Vec<(usize, usize)>, // (match ordinal, byte offset)
    total: usize,
}

impl Matches {
    fn scan(
        text: &str,
        query: &str,
        sensitive: bool,
        cancel: &std::sync::Weak<()>,
    ) -> Option<Self> {
        let pattern = RegexBuilder::new(&regex::escape(query))
            .case_insensitive(!sensitive)
            .build()
            .ok()?;
        let mut offsets = vec![];
        let mut total = 0;
        for hit in pattern.find_iter(text) {
            if total % STRIDE == 0
                || offsets
                    .last()
                    .is_some_and(|&(_, at)| hit.start() - at >= PAGE_BYTES)
            {
                if cancel.strong_count() == 0 {
                    return None;
                }
                offsets.push((total, hit.start()));
            }
            total += 1;
        }
        Some(Self {
            pattern,
            offsets,
            total,
        })
    }

    fn at(&self, text: &str, index: usize) -> Option<Range<usize>> {
        if index >= self.total {
            return None;
        }
        let k = self
            .offsets
            .partition_point(|&(n, _)| n <= index)
            .checked_sub(1)?;
        let (first, mut start) = self.offsets[k];
        for _ in first..index {
            start = self.pattern.find_at(text, start)?.end();
        }
        Some(self.pattern.find_at(text, start)?.range())
    }
}

pub(super) struct Find {
    pub(super) input: Entity<InputState>,
    _subscription: Subscription,
    sensitive: bool,
    pending: Option<Arc<()>>,
    matches: Option<Matches>,
    current: Option<(usize, Range<usize>)>,
    reveal: std::cell::Cell<bool>,
}

impl Find {
    fn new<T: Entry>(lang: vault::UiLanguage, w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(lang.text("Найти в версии", "Find in version"))
                .validate(|s, _| s.chars().count() <= 512 && !s.chars().any(char::is_control))
        });
        let subscription = cx.subscribe(
            &input,
            |d, field, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change)
                    && let Some(list) = T::list(d)
                    && list.find.as_ref().is_some_and(|f| f.input == field)
                {
                    list.search_version(cx);
                }
            },
        );
        Self {
            input,
            _subscription: subscription,
            sensitive: false,
            pending: None,
            matches: None,
            current: None,
            reveal: Default::default(),
        }
    }

    pub(super) fn total(&self) -> usize {
        self.matches.as_ref().map_or(0, |m| m.total)
    }

    pub(super) fn visible_match(&self, text: &str, page: usize) -> Option<Range<usize>> {
        let (_, range) = self.current.as_ref()?;
        let start = text.floor_char_boundary(page * PAGE_BYTES);
        let end = start + preview_page(text, page).len();
        (range.start < end && range.end > start).then(|| range.clone())
    }

    pub(super) fn describe(&self, cx: &App) -> serde_json::Value {
        serde_json::json!({"query":self.input.read(cx).value().to_string(),"caseSensitive":self.sensitive,
            "pending":self.pending.is_some(),"count":self.total(),"index":self.current.as_ref().map(|(i,_)|i),
            "startByte":self.current.as_ref().map(|(_,r)|r.start),"endByte":self.current.as_ref().map(|(_,r)|r.end)})
    }

    fn label(&self, text: &str, page: usize, accent: Rgba) -> StyledText {
        let part = preview_page(text, page);
        let start = text.floor_char_boundary(page * PAGE_BYTES);
        let end = start + part.len();
        let mut spans = Vec::new();
        if let Some(matches) = &self.matches {
            // The previous group can include a hit crossing the page cut.
            // No group extends further than PAGE_BYTES plus one UTF-8 query.
            let suffix = 512 * 4 + 4;
            let next = matches
                .offsets
                .partition_point(|&(_, offset)| offset < start);
            let group = next
                .checked_sub(1)
                .filter(|&i| start - matches.offsets[i].1 <= PAGE_BYTES + suffix)
                .unwrap_or(next);
            if let Some(&(_, offset)) = matches
                .offsets
                .get(group)
                .filter(|(_, offset)| *offset < end)
            {
                let limit = text.floor_char_boundary((end + suffix).min(text.len()));
                for hit in matches.pattern.find_iter(&text[offset..limit]) {
                    let range = offset + hit.start()..offset + hit.end();
                    if range.start >= end {
                        break;
                    }
                    if range.end <= start {
                        continue;
                    }
                    let active = self.current.as_ref().is_some_and(|(_, r)| *r == range);
                    spans.push((
                        range.start.max(start) - start..range.end.min(end) - start,
                        HighlightStyle {
                            background_color: Some(
                                accent.opacity(if active { 0.64 } else { 0.25 }).into(),
                            ),
                            ..Default::default()
                        },
                    ));
                }
            }
        }
        StyledText::new(part.to_owned()).with_highlights(spans)
    }
}

impl<T: Entry> List<T> {
    pub(super) fn finding_ime(&self, cx: &App) -> bool {
        self.find
            .as_ref()
            .is_some_and(|f| f.input.read(cx).is_composing())
    }

    pub(super) fn open_find(
        &mut self,
        lang: vault::UiLanguage,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        let f = self.find.get_or_insert_with(|| Find::new::<T>(lang, w, cx));
        f.input.update(cx, |field, cx| field.focus(w, cx));
        cx.notify();
    }

    pub(super) fn search_version(&mut self, cx: &mut Context<Desk>) {
        let (Some(f), Some(Ok(preview))) = (&mut self.find, &self.loaded) else {
            return;
        };
        f.pending = None;
        f.matches = None;
        f.current = None;
        f.reveal.set(false);
        cx.notify();
        let query = f.input.read(cx).value().to_string();
        if query.is_empty() || f.input.read(cx).is_composing() {
            return;
        }
        let sensitive = f.sensitive;
        let owner = Arc::new(());
        let ticket = Arc::downgrade(&owner);
        let cancel = ticket.clone();
        f.pending = Some(owner);
        let preview = preview.clone();
        let job = cx
            .background_executor()
            .spawn(async move { Matches::scan(&preview.text, &query, sensitive, &cancel) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |d, cx| {
                let Some(list) = T::list(d) else { return };
                let Some(f) = &mut list.find else { return };
                if !f
                    .pending
                    .as_ref()
                    .is_some_and(|v| ticket.ptr_eq(&Arc::downgrade(v)))
                {
                    return;
                }
                f.pending = None;
                f.matches = result;
                list.select_match(0);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn select_match(&mut self, index: usize) {
        let (Some(f), Some(Ok(preview))) = (&mut self.find, &self.loaded) else {
            return;
        };
        let Some(range) = f.matches.as_ref().and_then(|m| m.at(&preview.text, index)) else {
            return;
        };
        // Pages round each cut down to a character boundary.
        self.page = (preview.text.ceil_char_boundary(range.start + 1) - 1) / PAGE_BYTES;
        f.current = Some((index, range));
        f.reveal.set(true);
        self.text_scroll = Default::default();
    }

    pub(super) fn step_match(&mut self, back: bool) {
        let Some(f) = &self.find else { return };
        let total = f.total();
        if total == 0 {
            return;
        }
        let index = f.current.as_ref().map_or(0, |(i, _)| *i);
        self.select_match((index + if back { total - 1 } else { 1 }) % total);
    }

    pub(super) fn highlighted_preview(&self, text: &str, page: usize, accent: Rgba) -> Div {
        let start = text.floor_char_boundary(page * PAGE_BYTES);
        let reveal_change = self.reveal_change.take();
        let (styled, reveal) = if let Some(f) = &self.find {
            let at = f
                .current
                .as_ref()
                .filter(|_| f.reveal.take())
                .map(|(_, r)| r.start.saturating_sub(start));
            (f.label(text, page, accent), at)
        } else {
            let part = preview_page(text, page);
            let Some(at) = self
                .loaded
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .and_then(|p| p.comparison.as_ref()?.first_byte)
                .filter(|&at| {
                    at >= start
                        && (at < start + part.len() || at == text.len() && start + part.len() == at)
                })
            else {
                return div().child(part.to_owned());
            };
            let pos = at - start;
            let from = if pos == part.len() {
                part.floor_char_boundary(pos.saturating_sub(1))
            } else {
                pos
            };
            let end = part.ceil_char_boundary((from + 1).min(part.len()));
            let styled = StyledText::new(part.to_owned()).with_highlights([(
                from..end,
                HighlightStyle {
                    background_color: Some(accent.opacity(0.55).into()),
                    ..Default::default()
                },
            )]);
            (styled, reveal_change.then_some(from))
        };
        let layout = styled.layout().clone();
        let mut body = div().min_w_0().child(styled);
        if let Some(at) = reveal {
            let scroll = self.text_scroll.clone();
            body = body.child(
                canvas(
                    |_, _, _| (),
                    move |_, _, w, _| {
                        if let Some(pos) = layout.position_for_index(at) {
                            let y = scroll.offset().y + scroll.bounds().top() - pos.y + px(32.);
                            w.on_next_frame(move |w, _| {
                                scroll.set_offset(point(
                                    px(0.),
                                    y.clamp(-scroll.max_offset().y, px(0.)),
                                ));
                                w.refresh();
                            });
                        }
                    },
                )
                .absolute(),
            );
        }
        body
    }

    pub(super) fn find_bar(&self, d: &Desk, cx: &Context<Desk>) -> Div {
        let lang = d.appearance.language;
        let control = |id: usize, label: &'static str, tip: &'static str, action: Action| {
            let stamp = self.stamp.clone();
            div()
                .id(("version-find", id))
                .role(Role::Button)
                .aria_label(tip)
                .cursor_pointer()
                .rounded_sm()
                .px_1()
                .hover(|b| b.bg(d.chrome_hover()))
                .child(label)
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip).build(w, cx))
                .on_click(cx.listener(move |d, _, w, cx| Self::act(d, &stamp, action, w, cx)))
        };
        let Some(f) = &self.find else {
            let title = lang.text("Найти в версии", "Find in version");
            return div().child(control(0, title, title, Action::Find));
        };
        let count = if f.pending.is_some() {
            "…".to_string()
        } else {
            format!(
                "{} / {}",
                f.current.as_ref().map_or(0, |(i, _)| i + 1),
                f.total()
            )
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Input::new(&f.input))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        control(
                            1,
                            "Aa",
                            lang.text("Учитывать регистр", "Match case"),
                            Action::Case,
                        )
                        .when(f.sensitive, |b| b.bg(d.selected()).text_color(d.accent())),
                    )
                    .child(div().text_xs().flex_1().child(count))
                    .child(control(
                        2,
                        "↑",
                        lang.text("Предыдущее", "Previous match"),
                        Action::Match(true),
                    ))
                    .child(control(
                        3,
                        "↓",
                        lang.text("Следующее", "Next match"),
                        Action::Match(false),
                    ))
                    .child(control(
                        4,
                        "×",
                        lang.text("Закрыть поиск", "Close find"),
                        Action::CloseFind,
                    )),
            )
    }

    pub(super) fn toggle_case(&mut self, cx: &mut Context<Desk>) {
        if let Some(f) = &mut self.find {
            f.sensitive = !f.sensitive;
            self.search_version(cx);
        }
    }
}
