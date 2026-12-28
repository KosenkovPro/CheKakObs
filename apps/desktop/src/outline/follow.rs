use super::*;
use std::cell::Cell;

#[derive(Default)]
pub(super) struct Follow {
    start: Cell<usize>,
    last: Cell<Option<usize>>,
    restored: Cell<bool>,
    paused: Cell<bool>,
    force: Cell<bool>,
}

impl Tree {
    pub(crate) fn following(&self) -> bool {
        !self.follow.paused.get()
    }

    pub(super) fn keyboard_start(&self, start: usize) {
        self.follow.start.set(start);
    }
    pub(crate) fn keyboard_cursor(&self) -> Option<usize> {
        self.follow.last.get()
    }
    pub(crate) fn page_start(&self) -> usize {
        self.follow.start.get()
    }

    pub(crate) fn restore_start(&self, start: usize, paused: bool) {
        self.follow.paused.set(paused);
        self.follow.force.set(false);
        self.reveal.set(None);
        self.follow.start.set(
            if start < self.headings.len() && self.visible_from("", start).next().is_some() {
                start
            } else {
                0
            },
        );
        self.follow.restored.set(true);
    }

    pub(crate) fn previous_page(&self, limit: usize, scroll: &ScrollHandle) {
        self.follow
            .start
            .set(self.page_start().saturating_sub(limit));
        scroll.set_offset(point(px(0.), px(0.)));
    }

    pub(crate) fn follow_page(
        &self,
        current: Option<usize>,
        query: &str,
        limit: usize,
        dragging: bool,
        owner_active: bool,
    ) -> (usize, Option<usize>) {
        if !dragging && let Some(index) = self.take_reveal() {
            // Collapsing a branch can move the editor marker up to its
            // parent on the following paint. Keep the keyboard choice.
            self.follow.last.set(
                current
                    .and_then(|i| self.headings.get(i))
                    .and_then(|h| self.at_row(h.row)),
            );
            self.follow.force.set(false);
            self.reveal.set(None);
            return (self.display_start(query), Some(index));
        }
        if !query.is_empty() {
            return (self.display_start(query), None);
        }
        let state = &self.follow;
        if dragging {
            return (self.page_start(), None);
        }
        let moved = self.reveal.take();
        // The panel can be pinned and its owner switched out before the
        // first paint. Consume that initial cursor without scrolling the
        // background outline. Explicit navigation and moves still win.
        // A detached background panel has no cursor sample. Keep the
        // last known heading until its editor becomes active again.
        let changed = if owner_active {
            state.last.replace(current) != current
        } else {
            if current.is_some() {
                state.last.set(current);
            }
            false
        };
        if changed {
            self.clear_choice();
        }
        let restored = state.restored.replace(false);
        let force = state.force.replace(false);
        if moved.is_none() && !force && (restored || !changed || state.paused.get()) {
            return (self.page_start(), None);
        }
        let Some(index) = moved
            .or(current)
            .or_else(|| (!self.headings.is_empty()).then_some(0))
        else {
            return (self.page_start(), None);
        };
        let rank = if self.folded.is_empty() {
            index
        } else {
            let Some(rank) = self.visible("").position(|(i, _)| i == index) else {
                return (self.page_start(), None);
            };
            rank
        };
        let start = self.page_start();
        if rank < start || rank >= start.saturating_add(limit) {
            // Centre distant jumps without constructing every preceding row.
            state.start.set(rank.saturating_sub(limit / 2));
        }
        (self.page_start(), Some(index))
    }

    pub(crate) fn clamp_page(&self) {
        let start = self.page_start();
        if start > 0 && self.visible_from("", start).next().is_none() {
            self.reset_page();
            self.follow.force.set(true);
        }
    }

    pub(crate) fn reset_page(&self) {
        self.follow.start.set(0);
    }

    pub(crate) fn follow_controls(
        &self,
        lang: vault::UiLanguage,
        action: impl Fn(&mut Desk, u8, &mut Context<Desk>) + 'static,
        cx: &Context<Desk>,
    ) -> Div {
        let action = std::rc::Rc::new(action);
        let mut bar = div().flex().flex_wrap().gap_2().text_xs();
        for (i, label) in [
            (
                0,
                if self.follow.paused.get() {
                    lang.text("Включить слежение", "Resume following")
                } else {
                    lang.text("Приостановить слежение", "Pause following")
                },
            ),
            (1, lang.text("К разделу", "Reveal section")),
            (2, lang.text("← Ранее", "← Previous")),
        ] {
            if i == 2 && self.page_start() == 0 {
                continue;
            }
            let action = action.clone();
            bar = bar.child(
                div()
                    .id(("outline-follow", i as usize))
                    .role(Role::Button)
                    .cursor_pointer()
                    .py_1()
                    .child(label)
                    .on_click(cx.listener(move |desk, _, _, cx| action(desk, i, cx))),
            );
        }
        bar
    }
    pub(crate) fn follow_action(&self, action: u8, limit: usize, scroll: &ScrollHandle) {
        self.clear_choice();
        match action {
            0 => {
                let paused = !self.follow.paused.get();
                self.follow.paused.set(paused);
                self.follow.force.set(!paused);
            }
            1 => self.follow.force.set(true),
            _ => self.previous_page(limit, scroll),
        }
    }
}

pub(crate) fn reveal_row(row: Div, scroll: &ScrollHandle) -> Div {
    let scroll = scroll.clone();
    row.on_children_prepainted(move |children, w, _| {
        let Some(target) = children.last().copied() else {
            return;
        };
        let bounds = scroll.bounds();
        let delta = if target.top() < bounds.top() {
            bounds.top() - target.top()
        } else if target.bottom() > bounds.bottom() {
            bounds.bottom() - target.bottom()
        } else {
            return;
        };
        let mut offset = scroll.offset();
        offset.y += delta;
        scroll.set_offset(offset);
        w.request_animation_frame();
    })
}
