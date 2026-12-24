use super::*;
use std::sync::Weak;
use vault::mentions::Suggestions;

const PAGE: usize = 10;

#[derive(Clone)]
pub(super) enum Op {
    Search,
    Close,
    Page(usize),
    Link(usize, Arc<()>),
}

pub(super) struct Panel {
    path: String,
    revision: String,
    rules: String,
    vault: Weak<Vault>,
    token: Arc<()>,
    stamp: Arc<()>,
    offset: usize,
    result: Option<vault::Result<Suggestions>>,
}

impl Panel {
    pub(super) fn current(&self, desk: &Desk) -> bool {
        desk.sidebar_visible()
            && desk.right_tab() == RightTab::Outgoing
            && desk.link_tab().is_some_and(|t| self.matches(desk, t))
    }
    pub(crate) fn matches(&self, d: &Desk, t: &Tab) -> bool {
        self.vault.ptr_eq(&Arc::downgrade(&d.v))
            && self.rules == d.workspace.search.excluded
            && d.workspace.outgoing
            && t.n.path == self.path
            && t.n.rev == self.revision
    }
    pub(crate) fn stamp(&self) -> Arc<()> {
        self.stamp.clone()
    }
    pub(crate) fn page(&mut self, offset: usize) {
        if self
            .result
            .as_ref()
            .is_some_and(|r| r.as_ref().is_ok_and(|hits| offset < hits.items.len()))
        {
            self.offset = offset;
            self.stamp = Arc::new(());
        }
    }
    pub(crate) fn pick(
        &self,
        i: usize,
        stamp: &Arc<()>,
    ) -> Option<(String, vault::mentions::Mention)> {
        if !Arc::ptr_eq(&self.stamp, stamp) || !(self.offset..self.offset + PAGE).contains(&i) {
            return None;
        }
        self.result.as_ref()?.as_ref().ok()?.items.get(i).cloned()
    }
}

impl Desk {
    pub(crate) fn start_suggestions(
        &self,
        t: &Tab,
        window: Option<WindowId>,
        cx: &mut Context<Self>,
    ) -> vault::Result<Panel> {
        if t.opening
            || t.conflict.is_some()
            || t.e.read(cx).is_composing()
            || t.e.read(cx).value().as_ref() != t.n.text
        {
            return Err("Сначала сохраните исходную заметку".into());
        }
        let path = t.n.path.clone();
        let revision = t.n.rev.clone();
        let rules = self.workspace.search.excluded.clone();
        let v = self.v.clone();
        let token = Arc::new(());
        let cancel = Arc::downgrade(&token);
        let request = cancel.clone();
        let panel = Panel {
            path: path.clone(),
            revision: revision.clone(),
            rules: rules.clone(),
            vault: Arc::downgrade(&v),
            token,
            stamp: Arc::new(()),
            offset: 0,
            result: None,
        };
        let job = cx.background_executor().spawn(async move {
            v.outgoing_mentions(&path, &revision, &rules, || cancel.strong_count() == 0)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |d, cx| {
                let slot = match window {
                    None => d.sidebar.suggestions.as_mut(),
                    Some(id) => d
                        .window_mentions
                        .get_mut(&id)
                        .and_then(|r| r.suggestions.as_mut()),
                };
                if let Some(p) = slot
                    && request.ptr_eq(&Arc::downgrade(&p.token))
                {
                    p.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
        Ok(panel)
    }
    pub(super) fn suggest(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        match op {
            Op::Close => self.sidebar.suggestions = None,
            Op::Page(offset) => {
                if let Some(p) = &mut self.sidebar.suggestions {
                    p.page(offset);
                }
            }
            Op::Link(i, stamp) => {
                if !self.outgoing_writable(cx) {
                    self.status = "Перейдите в сохранённую исходную заметку".into();
                    return;
                }
                let Some(panel) = self
                    .sidebar
                    .suggestions
                    .as_ref()
                    .filter(|p| Arc::ptr_eq(&p.stamp, &stamp) && p.current(self))
                else {
                    self.status = "Обновите список упоминаний".into();
                    return;
                };
                let Some((target, hit)) = panel.pick(i, &stamp) else {
                    return;
                };
                let source = panel.path.clone();
                match self.apply_mention(&source, &target, &hit, w, cx) {
                    Ok(()) => {
                        self.sidebar.suggestions = None;
                        self.status = format!("Добавлена ссылка · {target}");
                    }
                    Err(e) => self.status = e,
                }
            }
            Op::Search => {
                let Some(t) = self.link_tab() else {
                    return;
                };
                match self.start_suggestions(t, None, cx) {
                    Ok(panel) => self.sidebar.suggestions = Some(panel),
                    Err(message) => self.status = message,
                }
            }
        }
        cx.notify();
    }

    pub(super) fn suggestions_view(&self, cx: &Context<Self>) -> Div {
        self.render_suggestions(
            self.sidebar.suggestions.as_ref(),
            self.outgoing_writable(cx),
            |id, label, cmd| self.outgoing_btn(id, label, cmd, cx).into_any_element(),
        )
    }

    pub(crate) fn render_suggestions(
        &self,
        panel: Option<&Panel>,
        writable: bool,
        action: impl Fn(usize, String, Cmd) -> AnyElement,
    ) -> Div {
        let button = |id, label: &str, op| action(162000 + id, label.into(), Cmd::Suggest(op));
        let mut view = div().flex().flex_col().text_xs().gap_1();
        let Some(p) = panel else {
            return view.child(button(0, "Найти упоминания без ссылок", Op::Search));
        };
        let Some(result) = &p.result else {
            return view
                .child("Поиск упоминаний…")
                .child(button(1, "Отменить", Op::Close));
        };
        view = view.child(
            div()
                .flex()
                .child(button(0, "Обновить", Op::Search))
                .child(button(1, "Скрыть", Op::Close)),
        );
        let hits = match result {
            Ok(hits) => hits,
            Err(e) => return view.child(e.clone()),
        };
        view = view.child(format!("Без ссылки · {}", hits.items.len()));
        if hits.skipped > 0 {
            view = view.child(format!("Пропущено целей · {}", hits.skipped));
        }
        if hits.truncated {
            view = view.child("Показана часть совпадений");
        }
        if p.offset > 0 {
            view = view.child(button(
                2,
                "← Ранее",
                Op::Page(p.offset.saturating_sub(PAGE)),
            ));
        }
        for (i, (path, hit)) in hits.items.iter().enumerate().skip(p.offset).take(PAGE) {
            let id = 10 + 3 * (i - p.offset);
            let line = format!(
                "{} · {}{}{}",
                hit.row + 1,
                hit.before.trim_start(),
                hit.text,
                hit.after.trim_end()
            );
            view = view
                .child(div().text_color(self.accent()).child(path.clone()))
                .child(action(
                    162000 + id,
                    line,
                    Cmd::LinkSource(p.path.clone(), Arc::new(hit.navigation())),
                ));
            let mut actions = div().flex().child(action(
                162001 + id,
                "Открыть".into(),
                Cmd::Open(path.clone()),
            ));
            if writable && hit.can_link() {
                actions = actions.child(button(id + 2, "Связать", Op::Link(i, p.stamp.clone())));
            }
            view = view.child(actions);
        }
        if p.offset + PAGE < hits.items.len() {
            view = view.child(button(3, "Далее →", Op::Page(p.offset + PAGE)));
        }
        view
    }
}
