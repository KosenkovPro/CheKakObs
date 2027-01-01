use super::*;
mod batch;
pub(crate) mod draft;
mod layout;
use batch::Batch;
pub(crate) mod mcp;
use gpui_component::input::Rope;
use std::sync::Weak;
use vault::mentions::Suggestions;

const PAGE: usize = 10;

fn target_title(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.eq_ignore_ascii_case("md") => stem,
        _ => name,
    }
}

fn link_action(lang: vault::UiLanguage, code: bool) -> &'static str {
    if code {
        lang.text("Вставить разметку", "Insert markup")
    } else {
        lang.text("Связать", "Link")
    }
}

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
    Issues(Option<usize>, Arc<()>),
    Select(Option<usize>),
    Link(usize, Arc<()>, bool),
    DraftLink(usize, Arc<()>),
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
    pub(crate) draft: bool,
    resume: Option<usize>,
    selection: Option<usize>,
    restoring_selection: bool,
    refresh_position: Option<String>,
    refresh_issue: Option<String>,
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
    issue_page: Option<usize>,
    result: Option<vault::Result<Suggestions>>,
}

impl Panel {
    pub(super) fn current(&self, desk: &Desk) -> bool {
        desk.sidebar_visible()
            && desk.inspector_shows(RightTab::Outgoing)
            && desk.outgoing_tab().is_some_and(|t| self.matches(desk, t))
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
        if let Some(id) = self.refresh_issue.take()
            && let Ok(hits) = &result
        {
            self.issue_page = layout::issue_page(hits, &id);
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
    pub(crate) fn show_issues(
        &mut self,
        page: Option<usize>,
        stamp: &Arc<()>,
    ) -> vault::Result<()> {
        let stale = "Обновите список упоминаний";
        let hits = self
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .ok_or(stale)?;
        if self.folded
            || self.batch.is_some()
            || !Arc::ptr_eq(&self.stamp, stamp)
            || hits.incomplete_targets.is_empty()
            || page.is_some_and(|n| n >= hits.incomplete_targets.len().div_ceil(PAGE))
        {
            return Err(stale.into());
        }
        self.issue_page = page;
        self.stamp = Arc::new(());
        Ok(())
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
    // The filter belongs to links. Typing returns navigation to those rows
    // without discarding the scan, resume position or a batch under review.
    pub(crate) fn filter_edited(&mut self) {
        if let Some(batch) = &mut self.batch {
            batch.filter_focused = true;
            self.reveal.set(false);
            self.stamp = Arc::new(());
        } else if self.selection.is_some() || self.restoring_selection {
            self.selection = None;
            self.restoring_selection = false;
            self.reveal.set(false);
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
        if !self.folded && self.batch.is_some() && crate::hotkeys::save_mentions(k) {
            return true;
        }
        !self.folded
            && !self.batch.as_ref().is_some_and(|b| b.filter_focused)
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
        if self.folded || (m.platform && !cfg!(target_os = "macos")) || (m.platform && m.control) {
            return None;
        }
        if let Some(batch) = self.batch.as_ref().filter(|b| b.filter_focused) {
            return (k.key == "tab"
                && !m.control
                && !m.platform
                && !m.alt
                && !m.shift
                && !e.is_held)
                .then(|| Cmd::Suggest(Op::FocusBatch(batch.cursor, self.stamp())));
        }
        let primary = crate::hotkeys::primary(m);
        // Keep review and bulk save on distinct gestures. Never promote a
        // repeated key from the normal list into a batch confirmation.
        if m.alt {
            if k.key != "enter" || e.is_held || self.batch.is_some() {
                return None;
            }
            let i = self.selection?;
            if primary {
                let (_, hit) = self.pick(i, &self.stamp)?;
                return Some(Cmd::LinkSource(
                    self.path.clone(),
                    Arc::new(hit.navigation()),
                ));
            }
            if m.shift {
                return None;
            }
            self.result.as_ref()?.as_ref().ok()?.repeated(i)?;
            return Some(Cmd::Suggest(Op::Preview(i, self.stamp())));
        }
        if let Some(b) = &self.batch {
            if !e.is_held && crate::hotkeys::save_mentions(k) && b.selected() > 0 {
                return Some(Cmd::Suggest(Op::Link(b.index, self.stamp(), true)));
            }
            if e.is_held || m.control || m.platform {
                return None;
            }
            let stamp = self.stamp();
            let op = match k.key.as_str() {
                "escape" => Op::Review(None, stamp),
                "enter" if m.shift => {
                    let page = b.visible();
                    let include = !b.included[page.clone()].iter().all(|v| *v);
                    Op::IncludeBatch(page, include, stamp)
                }
                "enter" => Op::IncludeBatch(b.cursor..b.cursor + 1, !b.included[b.cursor], stamp),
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
                if m.shift && primary {
                    if hit.can_link_draft() {
                        Some(Cmd::Suggest(Op::DraftLink(i, self.stamp())))
                    } else {
                        hit.can_link()
                            .then(|| Cmd::Suggest(Op::Link(i, self.stamp(), false)))
                    }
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
    /// Only a save of the same editor snapshot may promote a draft scan.
    /// Always rebuild edits from the new disk revision, even for equal text.
    pub(crate) fn refresh_saved_suggestions(
        &self,
        previous: &Panel,
        t: &Tab,
        window: Option<WindowId>,
        cx: &mut Context<Self>,
    ) -> Option<Panel> {
        if !previous.draft
            || previous.revision == t.n.rev
            || previous.path != t.n.path
            || previous.rules != self.workspace.search.excluded
            || !previous.vault.ptr_eq(&Arc::downgrade(&self.v))
        {
            return None;
        }
        let editor = match window {
            None => self.outgoing_source()?.1,
            Some(_) => t.e.clone(),
        };
        if previous.editor != editor.entity_id()
            || !ropey::extra::esoterica::ropes_are_instances(
                &previous.buffer,
                editor.read(cx).committed_text(),
            )
            || &previous.buffer != t.n.text.as_str()
        {
            return None;
        }
        let mut panel = self
            .start_suggestions(t, window, previous.anchor(), cx)
            .ok()?;
        panel.folded = previous.folded;
        Some(panel)
    }

    pub(crate) fn start_suggestions(
        &self,
        t: &Tab,
        window: Option<WindowId>,
        anchor: Option<Anchor>,
        cx: &mut Context<Self>,
    ) -> vault::Result<Panel> {
        let editor = if window.is_none() {
            self.outgoing_source()
                .filter(|(source, _)| source.e == t.e)
                .map(|(_, editor)| editor)
                .unwrap_or_else(|| t.e.clone())
        } else {
            t.e.clone()
        };
        if t.opening || t.conflict.is_some() || editor.read(cx).is_composing() {
            return Err(self
                .appearance
                .language
                .text(
                    "Завершите ввод и разрешите конфликт исходной заметки",
                    "Finish composing and resolve any source conflict",
                )
                .into());
        }
        let buffer = editor.read(cx).committed_text().clone();
        let draft = &buffer != t.n.text.as_str();
        let snapshot = draft.then(|| buffer.clone());
        let path = t.n.path.clone();
        let revision = t.n.rev.clone();
        let rules = self.workspace.search.excluded.clone();
        let v = self.v.clone();
        let token = Arc::new(());
        let cancel = Arc::downgrade(&token);
        let request = cancel.clone();
        let panel = Panel {
            batch: None,
            editor: editor.entity_id(),
            buffer,
            draft,
            resume: None,
            selection: None,
            refresh_issue: match window {
                None => self.sidebar.suggestions.as_ref(),
                Some(id) => self
                    .window_mentions
                    .get(&id)
                    .and_then(|r| r.suggestions.as_ref()),
            }
            .filter(|p| p.matches(self, t))
            .and_then(Panel::issue_anchor),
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
            issue_page: None,
            result: None,
        };
        let job = cx.background_executor().spawn(async move {
            v.outgoing_mentions_in(
                &path,
                &revision,
                &rules,
                snapshot.map(|rope| rope.to_string()),
                || cancel.strong_count() == 0,
            )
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
            None => self.outgoing_tab(),
            Some(h) => self
                .window_mentions
                .get(&h.window_id())
                .and_then(|r| r.source(self, RightTab::Outgoing)),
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
            Op::Issues(page, stamp) => self
                .sidebar
                .suggestions
                .as_mut()
                .ok_or("Обновите список упоминаний")?
                .show_issues(page, &stamp)?,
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
            Op::DraftLink(i, stamp) => {
                if !self.outgoing_draft_editable(cx) {
                    return Err("Вернитесь в редактор исходной заметки".into());
                }
                let t = self.outgoing_tab().ok_or("Откройте исходную заметку")?;
                let panel = self
                    .sidebar
                    .suggestions
                    .as_ref()
                    .ok_or("Обновите упоминания")?;
                let job = panel.prepare_draft(self, t, i, &stamp, None, cx)?;
                self.queue_draft(job, w, cx, |desk, _, cx| desk.outgoing_draft_editable(cx));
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
                let t = self.outgoing_tab().ok_or("Откройте исходную заметку")?;
                let anchor = self.sidebar.suggestions.as_ref().and_then(Panel::anchor);
                self.sidebar.suggestions = Some(self.start_suggestions(t, None, anchor, cx)?);
                self.sidebar.saved.suggestion_position = None;
            }
        }
        Ok(())
    }

    pub(crate) fn finish_draft_link(
        &mut self,
        editor: Entity<EditorState>,
        cx: &mut Context<Self>,
    ) {
        self.preview_draft(&editor, cx);
        self.status = crate::hotkeys::display_chord(self.appearance.language.text(
            "Разметка добавлена в черновик · Ctrl+Z для отмены",
            "Markup added to draft · Ctrl+Z to undo",
        ));
        self.checkpoint(cx);
        cx.notify();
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

    pub(crate) fn suggestion_link_control(
        &self,
        button: Stateful<Div>,
        cmd: &Cmd,
        panel: Option<&Panel>,
    ) -> Stateful<Div> {
        let Cmd::Suggest(Op::Link(index, stamp, false) | Op::DraftLink(index, stamp)) = cmd else {
            return button;
        };
        let Some((path, hit)) = panel
            .filter(|panel| Arc::ptr_eq(&panel.stamp, stamp))
            .and_then(|panel| panel.result.as_ref()?.as_ref().ok())
            .and_then(|hits| hits.items.get(*index))
        else {
            return button;
        };
        let action = link_action(self.appearance.language, hit.in_code_block());
        let target = path.clone();
        let candidate = hit.clone();
        let vault = Arc::downgrade(&self.v);
        let format = self.workspace.links;
        button
            .role(Role::Button)
            .aria_label(format!("{action} · {target}"))
            .min_w_0()
            .flex_1()
            .truncate()
            .px_2()
            .text_color(self.accent())
            .tooltip(move |w, cx| {
                let info = vault
                    .upgrade()
                    .map(|v| {
                        let markup = v.mention_markup(&candidate, format).unwrap_or_else(|e| e);
                        format!("{target}\n{markup}")
                    })
                    .unwrap_or_else(|| target.clone());
                gpui_component::tooltip::Tooltip::new(info).build(w, cx)
            })
    }

    pub(crate) fn suggestion_preview_button(
        &self,
        button: Stateful<Div>,
        cmd: &Cmd,
        panel: Option<&Panel>,
        window: Option<AnyWindowHandle>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(panel) = panel.filter(|_| self.workspace.page_preview) else {
            return button;
        };
        let (path, row) = match cmd {
            Cmd::Open(path) => (path.clone(), None),
            Cmd::LinkSource(path, hit) if !panel.draft => (path.clone(), Some(hit.row)),
            _ => return button,
        };
        let origin = crate::preview::SearchSource::Suggestion(Arc::downgrade(&panel.stamp), window);
        button.on_mouse_move(
            cx.listener(move |d, e, _, cx| d.search_preview(&path, row, origin.clone(), e, cx)),
        )
    }

    pub(super) fn suggestions_view(&self, scroll: &ScrollHandle, cx: &Context<Self>) -> Div {
        self.render_suggestions(
            scroll,
            self.sidebar.suggestions.as_ref(),
            self.outgoing_writable(cx) || self.outgoing_draft_editable(cx),
            |id, label, cmd| self.suggestion_btn(id, label, cmd, cx),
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
        let checking = self
            .draft_checks
            .values()
            .any(|r| r.pending() && r.stamp.ptr_eq(&Arc::downgrade(&p.stamp)));
        let writable = writable && !checking;
        if checking {
            view = view.child(
                div()
                    .px_2()
                    .text_color(self.accent())
                    .child(l.text("Проверка ссылки…", "Checking link…")),
            );
        } else if p.draft {
            view = view.child(div().px_2().text_color(self.muted_text()).child(l.text(
                "Черновик · по одной ссылке в редакторе. Для групповой замены сохраните заметку.",
                "Draft · insert one link at a time in the editor. Save to link multiple mentions.",
            )));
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
                    .when_some(
                        hits.first_incomplete
                            .clone()
                            .filter(|_| p.issue_page.is_none()),
                        |d, path| d.child(div().truncate().child(path)),
                    )
                    .child(l.text(
                        "Групповая замена недоступна. Проверьте цели и обновите список.",
                        "Batch linking is unavailable. Check the targets and refresh the list.",
                    )),
            );
            let toggle = if p.issue_page.is_some() {
                l.text("Скрыть подробности", "Hide details")
            } else {
                l.text("Показать причины", "Show reasons")
            };
            view = view.child(button(
                5,
                toggle,
                Op::Issues(p.issue_page.is_none().then_some(0), p.stamp()),
            ));
            if let Some(page) = p.issue_page {
                let pages = hits.incomplete_targets.len().div_ceil(PAGE);
                view = view.child(div().px_2().child(format!("{} / {}", page + 1, pages)));
                if page > 0 {
                    view = view.child(button(
                        6,
                        l.text("← Назад", "← Back"),
                        Op::Issues(Some(page - 1), p.stamp()),
                    ));
                }
                for (i, (path, reason)) in hits
                    .incomplete_targets
                    .iter()
                    .skip(page * PAGE)
                    .take(PAGE)
                    .enumerate()
                {
                    use vault::mentions::TargetIssue;
                    let label = match reason {
                        TargetIssue::AliasHeader => l.text(
                            "Не удалось прочитать псевдонимы YAML",
                            "Could not read YAML aliases",
                        ),
                        TargetIssue::ReadNote => {
                            l.text("Не удалось прочитать заметку", "Could not read note")
                        }
                        TargetIssue::MatchNames => l.text(
                            "Проверьте имя и список псевдонимов",
                            "Check the name and aliases",
                        ),
                    };
                    view = view.child(
                        div()
                            .px_2()
                            .whitespace_normal()
                            .child(path.clone())
                            .child(div().text_color(self.muted_text()).child(label))
                            .when(self.v.contains_note(path), |row| {
                                row.child(action(
                                    162050 + i,
                                    l.text("Открыть заметку", "Open note").into(),
                                    Cmd::Open(path.clone()),
                                ))
                            }),
                    );
                }
                if page + 1 < pages {
                    view = view.child(button(
                        7,
                        l.text("Вперёд →", "Forward →"),
                        Op::Issues(Some(page + 1), p.stamp()),
                    ));
                }
            }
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
                        "Tab из фильтра · Выбрать упоминание",
                        "Tab from filter · Select mention",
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
                if hit.in_code_block() {
                    row = row.child(div().px_2().text_color(self.accent()).child(l.text(
                        "Блок кода · разметка останется текстом",
                        "Code block · markup stays literal",
                    )));
                }
                if hits.overlapping_occurrence(i) {
                    row = row.child(div().px_2().text_color(self.accent()).child(l.text(
                        "Пересекается с другим упоминанием · только по одному",
                        "Overlaps another mention · link individually",
                    )));
                }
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
            if writable && (hit.can_link() || hit.can_link_draft()) {
                if let Some(indices) = hits.repeated(i) {
                    row = row.child(button(
                        80 + i - p.offset,
                        &format!(
                            "{} · {}…{}",
                            l.text("Связать одинаковые", "Link matching mentions"),
                            indices.len(),
                            if p.selection == Some(i) {
                                crate::hotkeys::display_chord(" · Alt+Enter")
                            } else {
                                String::new()
                            }
                        ),
                        Op::Preview(i, p.stamp()),
                    ));
                }
                let verb = link_action(l, hit.in_code_block());
                actions = actions.child(button(
                    id + 2,
                    &format!("{verb} · {}", target_title(path)),
                    if p.draft {
                        Op::DraftLink(i, p.stamp())
                    } else {
                        Op::Link(i, p.stamp(), false)
                    },
                ));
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
                        .child(div().px_2().text_color(self.muted_text()).child(
                            crate::hotkeys::display_chord(
                                l.text("Ctrl+Shift+Enter · Связать", "Ctrl+Shift+Enter · Link"),
                            ),
                        ));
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
