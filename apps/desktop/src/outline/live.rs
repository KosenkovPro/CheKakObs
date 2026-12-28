use super::*;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;

pub(crate) struct Live {
    pub(super) enter: Option<sidebar::Enter>,
    owner: EntityId,
    editor: EntityId,
    path: String,
    revision: String,
    window: Option<AnyWindowHandle>,
    pub(super) token: Arc<()>,
    epoch: Arc<()>,
    pub(super) text: Rope,
    pub(super) pending: Option<Task<()>>,
    _watch: Subscription,
}

impl Live {
    fn matches(&self, t: &Tab, e: &Entity<EditorState>, cx: &App) -> bool {
        self.owner == t.e.entity_id()
            && self.editor == e.entity_id()
            && self.path == t.n.path
            && self.revision == t.n.rev
            && self.window == t.popout
            && Arc::ptr_eq(&self.epoch, &t.outline.epoch)
            && ropes_are_instances(&self.text, e.read(cx).committed_text())
    }
}

impl Desk {
    pub(crate) fn outline_input(&self) -> Option<&Entity<InputState>> {
        if self.companion_kind() == Some(RightTab::Outline) {
            self.panel_note(RightTab::Outline)?.outline.input.as_ref()
        } else {
            self.outline_panel.as_ref()
        }
    }

    fn outline_source(&self) -> Option<(&Tab, Entity<EditorState>)> {
        if !self.workspace.outline
            || !self.sidebar_visible()
            || !self.inspector_shows(RightTab::Outline)
        {
            return None;
        }
        let t = self.panel_note(RightTab::Outline).filter(|t| !t.opening)?;
        let editor = if let Some(link) = self
            .selected_link(false)
            .filter(|l| l.source == t.e.entity_id())
        {
            link.editor()?
        } else {
            t.e.clone()
        };
        Some((t, editor))
    }
    pub(super) fn live_outline(&self, owner: EntityId, cx: &App) -> Option<&Live> {
        let (t, e) = self.outline_source()?;
        self.sidebar
            .outline
            .as_ref()
            .filter(|s| s.owner == owner && s.pending.is_none() && s.matches(t, &e, cx))
    }
    pub(super) fn outline_valid(&self, owner: EntityId, token: &Arc<()>, cx: &App) -> bool {
        self.live_outline(owner, cx)
            .is_some_and(|s| Arc::ptr_eq(token, &s.token))
            && self
                .outline_source()
                .is_some_and(|(_, e)| !e.read(cx).is_composing())
            && self
                .outline_input()
                .is_some_and(|q| !q.read(cx).is_composing())
    }
    pub(crate) fn can_mark_heading(&self, owner: EntityId, token: &Arc<()>, cx: &App) -> bool {
        self.workspace.bookmarks_enabled
            && self.outline_valid(owner, token, cx)
            && self.panel_note(RightTab::Outline).is_some_and(|t| {
                t.outline.revision == t.n.rev
                    && t.conflict.is_none()
                    && !t.e.read(cx).is_composing()
                    && t.e.read(cx).value().as_ref() == t.n.text
                    && !self.v.changed(&t.n.path, &t.n.rev)
            })
    }
    pub(crate) fn sync_outline(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let lang = self.appearance.language;
        if self.outline_source().is_none() {
            self.sidebar.outline = None;
            return;
        }
        let t = self.panel_note_mut(RightTab::Outline).unwrap();
        if t.outline.pending.is_some() {
            t.outline.update(&t.n);
        }
        let input = t.outline.bind_filter(lang, w, cx);
        t.outline.extend_drag(t.e.entity_id(), w, cx);
        if self.right_tab() == RightTab::Outline {
            self.outline_panel = Some(input);
        }
        let Some((t, e)) = self.outline_source() else {
            return;
        };
        if self
            .sidebar
            .outline
            .as_ref()
            .is_some_and(|s| s.matches(t, &e, cx))
        {
            return;
        }
        let text = e.read(cx).committed_text().clone();
        let reuse = t.outline.revision == t.n.rev && text == t.n.text.as_str();
        let mut live = Live {
            enter: None,
            owner: t.e.entity_id(),
            editor: e.entity_id(),
            path: t.n.path.clone(),
            revision: t.n.rev.clone(),
            window: t.popout,
            token: Arc::new(()),
            epoch: t.outline.epoch.clone(),
            text: text.clone(),
            pending: None,
            _watch: cx.observe(&e, |_, _, cx| cx.notify()),
        };
        if reuse {
            self.sidebar.outline = Some(live);
            self.poll_heading(cx);
            return;
        }
        if text.len() <= 32768 {
            self.sidebar.outline = Some(live);
            let text = text.to_string();
            let rows = vault::outline(&text);
            let digest = vault::outline_digest(&text);
            self.finish_outline(text, rows, digest, cx);
            return;
        }
        let token = Arc::downgrade(&live.token);
        live.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(90))
                .await;
            if token.strong_count() == 0 {
                return;
            }
            let (text, rows, digest) = cx
                .background_executor()
                .spawn(async move {
                    let text = text.to_string();
                    let rows = vault::outline(&text);
                    let digest = vault::outline_digest(&text);
                    (text, rows, digest)
                })
                .await;
            let _ = this.update(cx, |d, cx| {
                let Some(live) = d
                    .sidebar
                    .outline
                    .as_mut()
                    .filter(|s| token.ptr_eq(&Arc::downgrade(&s.token)))
                else {
                    return;
                };
                if let Some(task) = live.pending.take() {
                    task.detach();
                }
                let enter = live.enter.take();
                d.finish_outline(text, rows, digest, cx);
                if let Some(enter) = enter {
                    enter.dispatch(cx, move |d, input, duplicate, w, cx| {
                        if d.outline_input() == Some(input)
                            && d.sidebar
                                .outline
                                .as_ref()
                                .is_some_and(|s| token.ptr_eq(&Arc::downgrade(&s.token)))
                        {
                            d.open_first_heading(duplicate, w, cx);
                        }
                    });
                }
                cx.notify();
            });
        }));
        self.sidebar.outline = Some(live);
    }
    fn finish_outline(
        &mut self,
        text: String,
        rows: Vec<vault::Heading>,
        digest: history::Digest,
        cx: &mut Context<Self>,
    ) {
        if !self.outline_source().is_some_and(|(t, e)| {
            self.sidebar
                .outline
                .as_ref()
                .is_some_and(|s| s.matches(t, &e, cx))
        }) {
            self.sidebar.outline = None;
            return;
        }
        let t = self.panel_note_mut(RightTab::Outline).unwrap();
        if t.n.text == text {
            t.outline.install_snapshot(&t.n, rows, digest);
        } else {
            t.outline.install_buffer(rows, digest);
        }
        let epoch = t.outline.epoch.clone();
        self.sidebar.outline.as_mut().unwrap().epoch = epoch;
        self.poll_heading(cx);
    }
}
