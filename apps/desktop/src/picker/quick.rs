use super::*;

use sidebar::Origin;

impl Picker {
    pub(super) fn select_row(&mut self, index: usize) {
        self.cancel_enter();
        self.index = index;
        self.remember_blank_choice();
        self.scroll.scroll_to_item(index);
    }

    pub(super) fn remember_blank_choice(&self) {
        let Some(slot) = &self.blank_slot else { return };
        let mut saved = slot.borrow_mut();
        if self.rows.is_empty() {
            saved.remember(0, 0, None);
        } else if let Some((_, Cmd::Open(path))) = self.rows.get(self.index) {
            // The main picker adds a previous-page row, which isn't a file.
            let absolute = self.offset + self.index - usize::from(self.offset > 0);
            let page = vault::QuickTab::PAGE;
            saved.remember(absolute / page * page, absolute % page, Some(path));
        }
    }

    pub(super) fn cancel_enter(&mut self) {
        self.enter = None;
        if Arc::weak_count(&self.intent) > 0 {
            self.intent = Arc::new(());
        }
    }

    pub(super) fn finish_enter(&mut self, cx: &mut Context<Desk>) {
        let Some(enter) = self.enter.take() else {
            return;
        };
        let Some((_, Cmd::Open(target))) = self.rows.get(self.index) else {
            return;
        };
        let target = target.clone();
        let stamp = Arc::downgrade(&self.intent);
        enter.dispatch(cx, move |d, input, (origin, separate), w, cx| {
            let Some(p) = &d.picker else { return };
            if p.input != *input
                || !stamp.ptr_eq(&Arc::downgrade(&p.intent))
                || !matches!(p.mode, Mode::Quick)
                || p.pending
                || !origin.current(d)
                || !d.workspace.quick_switcher
                || d.jump_busy(cx)
                || d.rename.is_some()
                || d.deleting.is_some()
                || !matches!(p.rows.get(p.index), Some((_, Cmd::Open(path))) if *path == target)
            {
                return;
            }
            d.choose_with_tab(p.index, separate, w, cx);
        });
    }
}
impl Desk {
    pub(super) fn quick_enter(
        &mut self,
        separate: QuickTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &self.picker else { return };
        if !self.workspace.quick_switcher || !p.input.read(cx).focus_handle(cx).is_focused(w) {
            return;
        }
        let value = p.input.read(cx).value();
        if value.as_ref() != p.query {
            self.filter_picker(value.to_string(), 0, cx);
        } else if p
            .context
            .as_ref()
            .is_none_or(|snapshot| !snapshot.current(self))
        {
            // Do not redirect a selection from the previous recent-file order.
            self.sync_quick_picker(cx);
            return;
        }
        let origin = Origin::capture(self);
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if p.pending {
            p.enter = Some(sidebar::Enter::new(&p.input, (origin, separate), w, cx));
        } else {
            let i = p.index;
            self.choose_with_tab(i, separate, w, cx);
        }
    }

    pub(super) fn quick_page(&mut self, next: bool, whole: bool, cx: &mut Context<Self>) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if p.pending || p.rows.is_empty() || p.input.read(cx).value().as_ref() != p.query {
            return;
        }
        if whole {
            let offset = p.rows.iter().find_map(|(_, cmd)| match cmd {
                Cmd::Page(to) if (next && *to > p.offset) || (!next && *to < p.offset) => Some(*to),
                _ => None,
            });
            if let Some(offset) = offset {
                let query = p.query.clone();
                self.filter_picker(query, offset, cx);
            }
        } else {
            p.select_row(if next {
                (p.index + 8).min(p.rows.len() - 1)
            } else {
                p.index.saturating_sub(8)
            });
            cx.notify();
        }
    }
}

impl Desk {
    /// Only the saved YAML prefix is copied on the UI thread. The worker
    /// reads the edited prefix from a persistent snapshot without IME preedit.
    pub(crate) fn quick_snapshot(
        &self,
        query: &str,
        cx: &App,
    ) -> impl FnOnce() -> vault::quick::Index + Send + 'static {
        let index = self.quick_index.watching(self.quick_alias_epoch.clone());
        let mut drafts = Vec::new();
        if !query.trim().is_empty() {
            for tab in &self.tabs {
                if tab.opening {
                    continue;
                }
                let rope = tab.e.read(cx).committed_text();
                let saved = &tab.n.text;
                if !saved.starts_with("---") && !rope.chars().take(3).eq("---".chars()) {
                    continue;
                }
                let prefix = vault::quick::alias_prefix(saved.chars());
                drafts.push((tab.n.path.clone(), prefix, rope.clone()));
            }
        }
        move || {
            index.with_drafts(drafts.into_iter().map(|(path, saved, rope)| {
                let edited = vault::quick::alias_prefix(rope.chars());
                (path, saved, edited)
            }))
        }
    }
}
