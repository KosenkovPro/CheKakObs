use super::*;
pub(crate) mod mcp;
use std::sync::Weak;
use vault::mentions::Suggestions;

const PAGE: usize = 10;

#[derive(Clone)]
pub(super) enum Op {
    Search,
    Close,
    Fold(bool),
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
    folded: bool,
    result: Option<vault::Result<Suggestions>>,
}

impl Panel {
    pub(super) fn current(&self, desk: &Desk) -> bool {
        desk.sidebar_visible()
            && desk.inspector_shows(RightTab::Outgoing)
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
    pub(crate) fn folded(&self) -> bool {
        self.folded
    }
    pub(crate) fn fold(&mut self, folded: bool) {
        if self.folded != folded {
            self.folded = folded;
            self.stamp = Arc::new(());
        }
    }
    pub(crate) fn page(&mut self, offset: usize) {
        if !self.folded
            && self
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
        if self.folded
            || !Arc::ptr_eq(&self.stamp, stamp)
            || !(self.offset..self.offset + PAGE).contains(&i)
        {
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
            folded: false,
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
        if let Err(message) = self.try_suggest(op, w, cx) {
            self.status = message;
        }
        cx.notify();
    }
    pub(crate) fn try_suggest(
        &mut self,
        op: Op,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        match op {
            Op::Close => self.sidebar.suggestions = None,
            Op::Fold(folded) => self
                .sidebar
                .suggestions
                .as_mut()
                .ok_or("Обновите список упоминаний")?
                .fold(folded),
            Op::Page(offset) => self
                .sidebar
                .suggestions
                .as_mut()
                .ok_or("Обновите список упоминаний")?
                .page(offset),
            Op::Link(i, stamp) => {
                if !self.outgoing_writable(cx) {
                    return Err("Перейдите в сохранённую исходную заметку".into());
                }
                let panel = self
                    .sidebar
                    .suggestions
                    .as_ref()
                    .filter(|p| p.current(self))
                    .ok_or("Обновите список упоминаний")?;
                let (target, hit) = panel.pick(i, &stamp).ok_or("Обновите список упоминаний")?;
                let source = panel.path.clone();
                self.apply_mention(&source, &target, &hit, w, cx)?;
                self.sidebar.suggestions = None;
                self.status = format!("Добавлена ссылка · {target}");
            }
            Op::Search => {
                let t = self.link_tab().ok_or("Откройте исходную заметку")?;
                self.sidebar.suggestions = Some(self.start_suggestions(t, None, cx)?);
            }
        }
        Ok(())
    }

    pub(crate) fn link_excerpt(&self, hit: &vault::SearchHit) -> StyledText {
        let prefix = format!("{} · {}", hit.row + 1, hit.before.trim_start());
        let matched = hit.matched.replace('\n', " ");
        let span = prefix.len()..prefix.len() + matched.len();
        StyledText::new(format!("{prefix}{matched}{}", hit.after.trim_end())).with_highlights([(
            span,
            HighlightStyle {
                background_color: Some(self.selected().into()),
                color: Some(self.accent().into()),
                ..Default::default()
            },
        )])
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
        let l = self.appearance.language;
        let button = |id, label: &str, op| action(162000 + id, label.into(), Cmd::Suggest(op));
        let mut view = div().flex().flex_col().text_xs().gap_1();
        let title = l.text("Упоминания без ссылок", "Unlinked mentions");
        let Some(p) = panel else {
            return view.child(button(0, title, Op::Search));
        };
        let label = match &p.result {
            Some(Ok(hits)) => format!("{title} · {}", hits.occurrences()),
            _ => title.to_owned(),
        };
        view = view.child(button(4, &label, Op::Fold(!p.folded)));
        if p.folded {
            return view;
        }
        let Some(result) = &p.result else {
            return view
                .child(l.text("Поиск упоминаний…", "Finding mentions…"))
                .child(button(1, l.text("Отменить", "Cancel"), Op::Close));
        };
        view = view.child(
            div()
                .flex()
                .child(button(0, l.text("Обновить", "Refresh"), Op::Search))
                .child(button(1, l.text("Закрыть", "Close"), Op::Close)),
        );
        let hits = match result {
            Ok(hits) => hits,
            Err(e) => return view.child(e.clone()),
        };
        let total = hits.items.len();
        view = view.child(
            div()
                .px_2()
                .py_1()
                .text_color(self.muted_text())
                .child(if total == 0 {
                    l.text("Упоминаний без ссылок не найдено", "No unlinked mentions")
                        .to_owned()
                } else {
                    format!(
                        "{} · {}–{} {} {}",
                        l.text("Варианты", "Choices"),
                        p.offset + 1,
                        (p.offset + PAGE).min(total),
                        l.text("из", "of"),
                        total
                    )
                }),
        );
        if hits.skipped > 0 {
            view = view.child(format!(
                "{} · {}",
                l.text("Пропущено целей", "Skipped targets"),
                hits.skipped
            ));
        }
        if hits.truncated {
            view = view.child(l.text("Показана часть совпадений", "Showing partial results"));
        }
        if p.offset > 0 {
            view = view.child(button(
                2,
                l.text("← Ранее", "← Previous"),
                Op::Page(p.offset.saturating_sub(PAGE)),
            ));
        }
        for (i, (path, hit)) in hits.items.iter().enumerate().skip(p.offset).take(PAGE) {
            let id = 10 + 3 * (i - p.offset);
            let Some(group) = hits.alternatives(i) else {
                continue;
            };
            let first = i == p.offset || i == group.start;
            let last = i + 1 == group.end || i + 1 == p.offset + PAGE;
            if first {
                let line = format!(
                    "{} · {}{}{}",
                    hit.row + 1,
                    hit.before.trim_start(),
                    hit.text,
                    hit.after.trim_end()
                );
                view = view.child(action(
                    162000 + id,
                    line,
                    Cmd::LinkSource(p.path.clone(), Arc::new(hit.navigation())),
                ));
                if group.len() > 1 {
                    view = view.child(div().px_2().text_color(self.accent()).child(format!(
                        "{} · {}",
                        l.text("Выберите заметку", "Choose a note"),
                        group.len()
                    )));
                }
            }
            let target = path.clone();
            let item = div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap_1()
                .when(last, |d| {
                    d.pb_2().border_b_1().border_color(self.chrome_line())
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .gap_1()
                        .px_2()
                        .when(group.len() > 1, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_color(self.muted_text())
                                    .child(format!("{}/{}", i - group.start + 1, group.len())),
                            )
                        })
                        .child(
                            div()
                                .id(("suggest-target", i))
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_color(self.muted_text())
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(target.clone())
                                        .build(w, cx)
                                })
                                .child(path.clone()),
                        ),
                );
            let mut actions = div().flex().child(action(
                162001 + id,
                l.text("Открыть", "Open").into(),
                Cmd::Open(path.clone()),
            ));
            if writable && hit.can_link() {
                let button = button(
                    id + 2,
                    l.text("Связать", "Link"),
                    Op::Link(i, p.stamp.clone()),
                );
                actions = actions.child(self.mention_link_button(162000 + id, hit, button));
            }
            view = view.child(item.child(actions));
        }
        if p.offset + PAGE < hits.items.len() {
            view = view.child(button(
                3,
                l.text("Далее →", "Next →"),
                Op::Page(p.offset + PAGE),
            ));
        }
        view
    }
}
