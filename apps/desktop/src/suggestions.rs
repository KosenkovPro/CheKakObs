use super::*;
mod batch;
mod layout;
use batch::Batch;
pub(crate) mod mcp;
use gpui_component::input::Rope;
use std::sync::Weak;
use vault::mentions::Suggestions;

const PAGE: usize = 10;

pub(crate) struct Anchor {
    byte: usize,
    target: Option<(usize, String)>,
    selected: bool,
}

#[derive(Clone, Copy)]
pub(super) enum BatchChoice {
    TablesOnly,
    OutsideOnly,
    Invert,
}

#[derive(Clone)]
pub(super) enum Op {
    Search,
    Close,
    Fold(bool),
    Page(usize),
    Select(Option<usize>),
    Link(usize, Arc<()>, bool),
    Preview(usize, Arc<()>),
    Review(Option<usize>, Arc<()>),
    FocusBatch(usize, Arc<()>),
    IncludeBatch(std::ops::Range<usize>, bool, Arc<()>),
    ChooseBatch(BatchChoice, Arc<()>),
}

pub(super) struct Panel {
    batch: Option<Batch>,
    editor: EntityId,
    buffer: Rope,
    resume: Option<usize>,
    selection: Option<usize>,
    restoring_selection: bool,
    refresh_position: Option<String>,
    restore: Option<vault::SuggestionPosition>,
    reveal: std::cell::Cell<bool>,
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
    pub(crate) fn valid_buffer(&self, d: &Desk, t: &Tab, cx: &App) -> bool {
        self.matches(d, t)
            && !t.opening
            && t.conflict.is_none()
            && self.editor == t.e.entity_id()
            && ropey::extra::esoterica::ropes_are_instances(
                &self.buffer,
                t.e.read(cx).committed_text(),
            )
    }

    pub(crate) fn anchor(&self) -> Option<Anchor> {
        let hits = self.result.as_ref()?.as_ref().ok()?;
        let (target, hit) = hits.items.get(self.resume.unwrap_or(self.offset))?;
        Some(Anchor {
            byte: hit.source_span().start,
            target: Some((hit.source_span().end, target.clone())),
            selected: self.selection.is_some(),
        })
    }

    fn finish(&mut self, result: vault::Result<Suggestions>, anchor: Option<Anchor>) {
        if let Some(Anchor {
            byte: at,
            target,
            selected,
        }) = anchor
        {
            self.reveal.set(true);
            if let Ok(hits) = &result
                && !hits.items.is_empty()
            {
                let next = hits
                    .items
                    .partition_point(|(_, hit)| hit.source_span().start < at);
                let exact = target.and_then(|(end, path)| {
                    hits.items[next..]
                        .iter()
                        .take_while(|(_, hit)| hit.source_span().start == at)
                        .position(|(name, hit)| *name == path && hit.source_span().end == end)
                        .map(|pos| next + pos)
                });
                let index = exact.unwrap_or_else(|| {
                    if next < hits.items.len() {
                        next
                    } else {
                        hits.alternatives(next - 1)
                            .map_or(next - 1, |group| group.start)
                    }
                });
                self.offset = index / PAGE * PAGE;
                self.resume = Some(index);
                self.selection =
                    (selected && self.restoring_selection && !self.folded).then_some(index);
            }
        }
        if let Some(position) = self.restore.take()
            && let Ok(hits) = &result
        {
            self.restore_choice(position, hits);
        }
        self.restoring_selection = false;
        self.refresh_position = None;
        self.result = Some(result);
    }

    pub(crate) fn stamp(&self) -> Arc<()> {
        self.stamp.clone()
    }
    pub(crate) fn folded(&self) -> bool {
        self.folded
    }
    pub(crate) fn fold(&mut self, folded: bool) {
        if self.folded != folded {
            self.batch = None;
            self.folded = folded;
            self.restoring_selection = false;
            self.selection = None;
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
            self.batch = None;
            self.offset = offset;
            self.resume = None;
            self.selection = None;
            self.reveal.set(true);
            self.stamp = Arc::new(());
        }
    }
    pub(crate) fn select(&mut self, index: Option<usize>) -> vault::Result<()> {
        if let Some(i) = index {
            if self.folded
                || !self
                    .result
                    .as_ref()
                    .is_some_and(|r| r.as_ref().is_ok_and(|h| i < h.items.len()))
            {
                return Err("Обновите список упоминаний".into());
            }
            self.offset = i / PAGE * PAGE;
            self.resume = Some(i);
            self.reveal.set(true);
        }
        self.restoring_selection = false;
        self.batch = None;
        self.selection = index;
        self.stamp = Arc::new(());
        Ok(())
    }

    fn step(&self, direction: &str) -> Option<usize> {
        if self.folded {
            return None;
        }
        let hits = self.result.as_ref()?.as_ref().ok()?;
        let last = hits.items.len().checked_sub(1)?;
        let at = self.selection.or(self.resume).unwrap_or(self.offset);
        Some(match direction {
            "left" => {
                let start = hits.alternatives(at)?.start;
                if start == 0 {
                    at
                } else {
                    hits.alternatives(start - 1)?.start
                }
            }
            "right" => {
                let end = hits.alternatives(at)?.end;
                if end > last { at } else { end }
            }
            "first" => 0,
            "last" => last,
            "up" => at.saturating_sub(1),
            "down" if self.selection.is_none() => at,
            "down" => (at + 1).min(last),
            "pageUp" => at.saturating_sub(PAGE),
            "pageDown" => (at + PAGE).min(last),
            _ => return None,
        })
    }

    // A held or unavailable action must not fall through to the existing links list.
    pub(crate) fn reserves_key(&self, e: &KeyDownEvent) -> bool {
        let k = &e.keystroke;
        let m = k.modifiers;
        !self.folded
            && (k.key == "enter" || (!m.control && !m.platform && !m.alt))
            && (self.selection.is_some() || self.restoring_selection || self.batch.is_some())
            && matches!(
                e.keystroke.key.as_str(),
                "enter"
                    | "tab"
                    | "escape"
                    | "up"
                    | "down"
                    | "pageup"
                    | "pagedown"
                    | "home"
                    | "end"
                    | "left"
                    | "right"
            )
    }

    pub(crate) fn key_command(&self, e: &KeyDownEvent) -> Option<Cmd> {
        let k = &e.keystroke;
        let m = k.modifiers;
        if self.folded || m.alt {
            return None;
        }
        if let Some(b) = &self.batch {
            if e.is_held || m.control || m.platform {
                return None;
            }
            let stamp = self.stamp();
            let op = match k.key.as_str() {
                "escape" => Op::Review(None, stamp),
                "enter" if !m.shift => {
                    Op::IncludeBatch(b.cursor..b.cursor + 1, !b.included[b.cursor], stamp)
                }
                _ => Op::FocusBatch(b.step(outline::direction(e, true)?)?, stamp),
            };
            return Some(Cmd::Suggest(op));
        }
        if self.restoring_selection && k.key == "escape" {
            return Some(Cmd::Suggest(Op::Select(None)));
        }
        if k.key == "tab" && !m.control && !m.platform && !e.is_held {
            let next = if self.selection.is_some() {
                None
            } else if m.shift {
                return None;
            } else {
                Some(self.resume.unwrap_or(self.offset))
            };
            if let Some(i) = next {
                self.pick(i, &self.stamp)?;
            }
            return Some(Cmd::Suggest(Op::Select(next)));
        }
        let i = self.selection?;
        if let Some(next) = outline::direction(e, true).and_then(|dir| self.step(dir)) {
            return Some(Cmd::Suggest(Op::Select(Some(next))));
        }
        match k.key.as_str() {
            "escape" if !e.is_held => Some(Cmd::Suggest(Op::Select(None))),
            "enter" if !e.is_held => {
                let (target, hit) = self.pick(i, &self.stamp)?;
                if m.shift && (m.control || m.platform) {
                    hit.can_link()
                        .then(|| Cmd::Suggest(Op::Link(i, self.stamp(), false)))
                } else if m.shift {
                    Some(Cmd::Open(target))
                } else {
                    Some(Cmd::LinkSource(
                        self.path.clone(),
                        Arc::new(hit.navigation()),
                    ))
                }
            }
            _ => None,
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
        anchor: Option<Anchor>,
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
            batch: None,
            editor: t.e.entity_id(),
            buffer: t.e.read(cx).committed_text().clone(),
            resume: None,
            selection: None,
            refresh_position: anchor.as_ref().and_then(|a| {
                a.target
                    .as_ref()
                    .map(|(end, path)| layout::candidate(a.byte, *end, path))
            }),
            restore: None,
            restoring_selection: anchor.as_ref().is_some_and(|a| a.selected),
            reveal: std::cell::Cell::new(false),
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
                    p.finish(result, anchor);
                    cx.notify();
                }
            });
        })
        .detach();
        Ok(panel)
    }
    pub(crate) fn resume_suggestions(
        &mut self,
        window: Option<AnyWindowHandle>,
        source: &str,
        target: &str,
        at: usize,
        saved: crate::backlinks::SavedMention,
        cx: &mut Context<Self>,
    ) {
        let tab = match window {
            None => self.link_tab(),
            Some(h) => self.window_tab(h),
        };
        let panel = tab
            .filter(|t| t.n.path == source && t.n.rev == saved.revision)
            .and_then(|t| {
                self.start_suggestions(
                    t,
                    window.map(|h| h.window_id()),
                    Some(Anchor {
                        byte: at,
                        target: None,
                        selected: match window {
                            None => self.sidebar.suggestions.as_ref(),
                            Some(h) => self
                                .window_mentions
                                .get(&h.window_id())
                                .and_then(|r| r.suggestions.as_ref()),
                        }
                        .is_some_and(|p| p.selection.is_some()),
                    }),
                    cx,
                )
                .ok()
            });
        self.status = saved.warning.unwrap_or_else(|| {
            if panel.is_some() {
                format!("Добавлена ссылка · {target}")
            } else {
                format!("Добавлена ссылка · {target} · обновите упоминания")
            }
        });
        match window {
            None => self.sidebar.suggestions = panel,
            Some(h) => {
                if let Some(rail) = self.window_mentions.get_mut(&h.window_id()) {
                    rail.suggestions = panel;
                }
            }
        }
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
            Op::Close => {
                self.sidebar.saved.suggestion_position = None;
                self.sidebar.suggestions = None;
            }
            Op::Fold(folded) => self
                .sidebar
                .suggestions
                .as_mut()
                .ok_or("Обновите список упоминаний")?
                .fold(folded),
            Op::Select(index) => self
                .sidebar
                .suggestions
                .as_mut()
                .ok_or("Обновите список упоминаний")?
                .select(index)?,
            Op::Page(offset) => self
                .sidebar
                .suggestions
                .as_mut()
                .ok_or("Обновите список упоминаний")?
                .page(offset),
            op @ (Op::Preview(..)
            | Op::Review(..)
            | Op::FocusBatch(..)
            | Op::IncludeBatch(..)
            | Op::ChooseBatch(..)) => {
                if !self
                    .sidebar
                    .suggestions
                    .as_ref()
                    .is_some_and(|p| p.current(self))
                {
                    return Err("Обновите список упоминаний".into());
                }
                if matches!(op, Op::Preview(..)) && !self.outgoing_writable(cx) {
                    return Err("Сохраните заметку".into());
                }
                self.sidebar.suggestions.as_mut().unwrap().batch_action(
                    op,
                    &self.v,
                    self.workspace.links,
                )?;
            }
            Op::Link(i, stamp, batch) => {
                if !self.outgoing_writable(cx) {
                    return Err("Перейдите в сохранённую исходную заметку".into());
                }
                let panel = self
                    .sidebar
                    .suggestions
                    .as_ref()
                    .filter(|p| p.current(self))
                    .ok_or("Обновите список упоминаний")?;
                let (target, hits) = panel.for_save(i, &stamp, batch, self.workspace.links)?;
                let source = panel.path.clone();
                let saved = self.apply_mentions(&source, &target, &hits, w, cx)?;
                self.resume_suggestions(
                    None,
                    &source,
                    &target,
                    hits[0].source_span().start,
                    saved,
                    cx,
                );
            }
            Op::Search => {
                let t = self.link_tab().ok_or("Откройте исходную заметку")?;
                let anchor = self.sidebar.suggestions.as_ref().and_then(Panel::anchor);
                self.sidebar.suggestions = Some(self.start_suggestions(t, None, anchor, cx)?);
                self.sidebar.saved.suggestion_position = None;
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

    pub(super) fn suggestions_view(&self, scroll: &ScrollHandle, cx: &Context<Self>) -> Div {
        self.render_suggestions(
            scroll,
            self.sidebar.suggestions.as_ref(),
            self.outgoing_writable(cx),
            |id, label, cmd| self.outgoing_btn(id, label, cmd, cx).into_any_element(),
        )
    }

    pub(crate) fn render_suggestions(
        &self,
        scroll: &ScrollHandle,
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
        let reveal = !p.folded && p.reveal.replace(false);
        let hits = match result {
            Ok(hits) => hits,
            Err(e) => {
                return view
                    .child(e.clone())
                    .when(reveal, |d| outline::reveal_row(d, scroll));
            }
        };
        if let Some(batch) = &p.batch {
            return self.render_suggestion_batch(
                view,
                p,
                batch,
                hits,
                writable,
                &button,
                reveal.then_some(scroll),
            );
        }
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
            let issue = format!(
                "{} · {}   {} · {}",
                l.text("Не полностью проверено целей", "Targets not fully checked"),
                hits.skipped,
                l.text("Заголовки YAML", "YAML headers"),
                hits.incomplete_headers,
            );
            view = view.child(
                div()
                    .px_2()
                    .child(issue)
                    .when_some(hits.first_incomplete.clone(), |d, path| {
                        d.child(div().truncate().child(path))
                    })
                    .child(l.text(
                        "Групповая замена недоступна. Проверьте цели и обновите список.",
                        "Batch linking is unavailable. Check the targets and refresh the list.",
                    )),
            );
        }
        if hits.truncated {
            view = view.child(l.text("Показана часть совпадений", "Showing partial results"));
        }
        if total == 0 && reveal {
            return outline::reveal_row(view, scroll);
        }
        if total > 0 {
            view = view.child(div().px_2().text_color(self.muted_text()).child(
                if p.selection.is_some() {
                    l.text(
                        "↑↓ Варианты   ←→ Упоминания   Enter · К тексту   Shift + Enter · Открыть   Esc · Назад",
                        "↑↓ Choices   ←→ Mentions   Enter · Go   Shift + Enter · Open   Esc · Back",
                    )
                } else {
                    l.text(
                        "Tab из пустого фильтра · Выбор",
                        "Tab from empty filter · Select",
                    )
                },
            ));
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
            let mut row = div().flex().flex_col().min_w_0().gap_1();
            if first {
                let line = format!(
                    "{} · {}{}{}{}",
                    hit.row + 1,
                    hit.before.trim_start(),
                    hit.text,
                    if hit.clipped() { "…" } else { "" },
                    hit.after.trim_end()
                );
                row = row.child(action(
                    162000 + id,
                    line,
                    Cmd::LinkSource(p.path.clone(), Arc::new(hit.navigation())),
                ));
                if group.len() > 1 {
                    row = row.child(div().px_2().text_color(self.accent()).child(format!(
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
                if let Some(indices) = hits.repeated(i) {
                    row = row.child(button(
                        80 + i - p.offset,
                        &format!(
                            "{} · {}…",
                            l.text("Связать одинаковые", "Link matching mentions"),
                            indices.len()
                        ),
                        Op::Preview(i, p.stamp()),
                    ));
                }
                let button = button(
                    id + 2,
                    l.text("Связать", "Link"),
                    Op::Link(i, p.stamp.clone(), false),
                );
                actions = actions.child(self.mention_link_button(162000 + id, hit, button));
            }
            if p.selection == Some(i) {
                row = row
                    .rounded_sm()
                    .bg(self.selected())
                    .border_l_2()
                    .border_color(self.accent());
                if writable && let Ok(markup) = self.v.mention_markup(hit, self.workspace.links) {
                    row = row
                        .child(div().px_2().whitespace_normal().child(markup))
                        .child(div().px_2().text_color(self.muted_text()).child(l.text(
                            "Ctrl/⌘ + Shift + Enter · Связать",
                            "Ctrl/⌘ + Shift + Enter · Link",
                        )));
                }
            }
            let item = row.child(item.child(actions));
            view = view.child(if reveal && i == p.resume.unwrap_or(p.offset) {
                outline::reveal_row(div().child(item), scroll)
            } else {
                item
            });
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
