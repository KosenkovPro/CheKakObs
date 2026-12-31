use super::*;

const STALE: &str = "Обновите сохранённую заметку и представление базы";

#[derive(PartialEq, Eq)]
pub(crate) struct AnchorEdit {
    owner: RangeOwner,
    mirror: Option<EntityId>,
    base: String,
    base_revision: String,
    range: std::ops::Range<usize>,
    fragment: String,
}

pub(crate) struct AnchorTransfer {
    pub edit: AnchorEdit,
    pub at: Location,
    pub clear: bool,
    pub token: Weak<()>,
}

impl Desk {
    pub(crate) fn prepare_anchor(
        &self,
        at: Location,
        clear: bool,
        token: &Weak<()>,
        window: AnyWindowHandle,
        cx: &App,
    ) -> vault::Result<AnchorEdit> {
        let stale = STALE;
        if !self.live_in_host(at.0)
            || !self.workspace.bases
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || cx.has_active_drag()
            || self.zoom.is_some()
        {
            return Err(stale.into());
        }
        match at.0 {
            Host::Window(id)
                if !self
                    .window_blocks
                    .get(&id)
                    .is_some_and(|v| v.active && v.window == window) =>
            {
                return Err(stale.into());
            }
            Host::Pane(_) if self.has_window(window) => return Err(stale.into()),
            _ => {}
        }
        if clear {
            if !self.can_clear_anchor(at) {
                return Err(stale.into());
            }
        } else {
            self.pin_candidate(at).ok_or(stale)?;
        }
        let (view, owner) = self.range_view(Some(at), cx)?;
        let owner = owner.ok_or(stale)?;
        if !token.ptr_eq(&Arc::downgrade(&view.generation)) || owner.path != owner.origin {
            return Err(stale.into());
        }
        let linked = self.linked_block_host(at.0, cx);
        let tab = if let Some((tab, _)) = &linked {
            Some(*tab)
        } else {
            match at.0 {
                Host::Pane(PaneTarget::Active) if self.selected_link(false).is_none() => {
                    self.visible_note().filter(|t| t.popout.is_none())
                }
                Host::Window(_) => self.window_tab(window),
                Host::Pane(pane) => pane.pane(self).and_then(|p| {
                    self.tabs
                        .iter()
                        .find(|t| t.n.path == p.state.selected && t.popout.is_none())
                }),
            }
        }
        .filter(|t| {
            t.e.entity_id() == owner.editor
                && !t.picture_paste.pending()
                && !t.html_paste.pending()
                && t.e.read(cx).is_editable()
        })
        .ok_or(stale)?;
        let slot = self
            .range_blocks(at.0)
            .and_then(|b| b.slots.get(&at.1))
            .ok_or(stale)?;
        let doc = view
            .data
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .ok_or(stale)?;
        let (range, fragment) = slot
            .def
            .view_anchor_edit(&self.v, &tab.n, at.1, &view.path, doc, clear)?;
        // The core and the editor's atomic replacement API both use UTF-8 bytes.
        if !tab.e.read(cx).can_replace_exact_range(&range) || fragment.contains(['\r', '\0']) {
            return Err(stale.into());
        }
        vault::check_body_position(&tab.n.text, range.start)?;
        Ok(AnchorEdit {
            owner,
            mirror: linked.map(|(_, editor)| editor.entity_id()),
            base: view.path.clone(),
            base_revision: doc.file_revision().ok_or(stale)?.to_owned(),
            range,
            fragment,
        })
    }

    pub(in crate::bases) fn edit_embed_anchor(
        &mut self,
        at: Location,
        clear: bool,
        token: &Weak<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if let Some(request) = self.submit_anchor(at, clear, token, w, cx)? {
            let Host::Window(id) = at.0 else {
                return Err(STALE.into());
            };
            let pop = self
                .window_blocks
                .get(&id)
                .and_then(|host| host.popout.upgrade())
                .ok_or(STALE)?;
            w.defer(cx, move |w, cx| {
                let _ = pop.update(cx, |p, cx| p.apply_link_anchor(request, w, cx));
            });
        }
        Ok(())
    }

    pub(super) fn submit_anchor(
        &mut self,
        at: Location,
        clear: bool,
        token: &Weak<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<Option<AnchorTransfer>> {
        let edit = self.prepare_anchor(at, clear, token, w.window_handle(), cx)?;
        if edit.mirror.is_some() {
            match at.0 {
                Host::Pane(pane) => {
                    if !self.try_edit_main_link(pane, w, cx) {
                        return Err(self.status.clone());
                    }
                }
                Host::Window(_) => {
                    return Ok(Some(AnchorTransfer {
                        edit,
                        at,
                        clear,
                        token: token.clone(),
                    }));
                }
            }
        } else if let Host::Pane(pane) = at.0
            && pane != PaneTarget::Active
            && !self.focus_base_host(pane, w, cx)
        {
            return Err(STALE.into());
        }
        edit.apply(self, matches!(at.0, Host::Window(_)), w, cx)?;
        Ok(None)
    }
}

impl AnchorEdit {
    pub(crate) fn writer(&self) -> EntityId {
        self.owner.editor
    }

    pub(crate) fn matches_editor(&self, id: Option<EntityId>) -> bool {
        self.mirror.is_some() && self.mirror == id
    }

    pub(crate) fn apply(
        self,
        d: &mut Desk,
        detached: bool,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        let window = detached.then(|| w.window_handle());
        let tab = match window {
            Some(h) => d.window_tab(h),
            None => d
                .visible_note()
                .filter(|_| d.selected_link(false).is_none()),
        }
        .ok_or(STALE)?;
        let state = tab.e.read(cx);
        if tab.e.entity_id() != self.owner.editor
            || tab.popout != window
            || tab.n.path != self.owner.path
            || tab.n.rev != self.owner.revision
            || tab.opening
            || tab.conflict.is_some()
            || tab.draft.is_some()
            || tab.picture_paste.pending()
            || tab.html_paste.pending()
            || !state.is_editable()
            || state.is_composing()
            || state.value().as_ref() != tab.n.text
            || d.v.changed(&tab.n.path, &tab.n.rev)
            || d.v.base_changed(&self.base, &self.base_revision)
        {
            return Err(STALE.into());
        }
        let editor = tab.e.clone();
        let prefix = &tab.n.text[..self.range.start];
        let suffix = &tab.n.text[self.range.end..];
        let accepted = editor.update(cx, |e, cx| {
            e.replace_exact_edit(self.range, self.fragment.clone(), w, cx)
        });
        if !accepted {
            return Err(STALE.into());
        }
        let actual = editor.read(cx).value();
        let exact = actual
            .strip_prefix(prefix)
            .and_then(|tail| tail.strip_prefix(self.fragment.as_str()))
            == Some(suffix);
        d.preview_draft(&editor, cx);
        d.checkpoint(cx);
        cx.notify();
        if !exact {
            return Err("Проверьте текст заметки перед повторной правкой якоря".into());
        }
        Ok(())
    }
}
