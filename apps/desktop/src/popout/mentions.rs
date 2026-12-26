use super::*;
use crate::search_navigation::WindowHit;
use palette::Target;
mod layout;

pub(crate) struct Rail {
    window: AnyWindowHandle,
    pub(crate) tags: Option<vault::WindowTags>,
    pin: Option<EntityId>,
    pub(crate) visible: bool,
    pub(crate) kind: RightTab,
    pub(super) index: references::Index,
    pub(crate) panel: backlinks::Panel,
    pub(crate) suggestions: Option<suggestions::Panel>,
    jump: Arc<()>,
    pub(crate) error: Option<String>,
}

impl Rail {
    pub(crate) fn pinned_to(&self, id: EntityId) -> bool {
        self.pin == Some(id)
    }
    pub(super) fn set_pin(&mut self, pin: Option<EntityId>) {
        self.pin = pin;
        self.jump = Arc::new(());
        self.error = None;
    }

    pub(crate) fn is_mentions(&self) -> bool {
        matches!(self.kind, RightTab::Backlinks | RightTab::Mentions)
    }
    pub(super) fn switch(&mut self, kind: RightTab) {
        if kind != RightTab::Outgoing {
            self.suggestions = None;
        }
        self.kind = kind;
        self.index.select_filter(kind);
        self.jump = Arc::new(());
        self.error = None;
        if !self.is_mentions() {
            self.panel.reset();
        }
    }

    pub(crate) fn id(&self) -> EntityId {
        self.panel.filter.entity_id()
    }
    pub(crate) fn source<'a>(&self, d: &'a Desk) -> Option<&'a Tab> {
        let current = || {
            Target::current(d, self.window)?
                .note(d, self.window)
                .map(|(t, _)| t)
        };
        self.pin
            .and_then(|id| d.link_source(id))
            .or_else(current)
            .filter(|t| !t.opening)
    }
}

impl Desk {
    pub(super) fn has_rail(&self) -> bool {
        self.workspace.backlinks
            || self.workspace.outgoing
            || self.workspace.outline
            || self.workspace.properties
            || self.workspace.footnotes
            || self.workspace.tags
    }
    pub(super) fn rail_enabled(&self, kind: RightTab) -> bool {
        match kind {
            RightTab::History => false,
            RightTab::Outline => self.workspace.outline,
            RightTab::Footnotes => self.workspace.footnotes,
            RightTab::Tags => self.workspace.tags,
            RightTab::Properties => self.workspace.properties,
            RightTab::Outgoing => self.workspace.outgoing,
            _ => self.workspace.backlinks,
        }
    }
    pub(super) fn default_rail(&self) -> RightTab {
        if self.workspace.backlinks {
            RightTab::Backlinks
        } else if self.workspace.outline {
            RightTab::Outline
        } else if self.workspace.outgoing {
            RightTab::Outgoing
        } else if self.workspace.footnotes {
            RightTab::Footnotes
        } else if self.workspace.properties {
            RightTab::Properties
        } else {
            RightTab::Tags
        }
    }
    pub(crate) fn rail_by_id(&self, id: EntityId) -> Option<&Rail> {
        self.window_mentions.values().find(|r| r.id() == id)
    }
    pub(super) fn rail_focused(&self, w: &Window, cx: &App) -> bool {
        self.window_mentions
            .get(&w.window_handle().window_id())
            .is_some_and(|r| {
                r.visible
                    && if r.kind == RightTab::Tags {
                        self.tag_filter_focused(Some(w.window_handle().window_id()), w, cx)
                    } else if r.is_mentions() {
                        r.panel.filter.read(cx).focus_handle(cx).is_focused(w)
                    } else {
                        r.index.focused(w, cx)
                    }
            })
    }
    pub(crate) fn focus_window_note(&self, w: &mut Window, cx: &mut App) {
        let h = w.window_handle();
        let editor = match Target::current(self, h) {
            Some(Target::Editor(_)) => self.window_tab(h).map(|t| t.e.clone()),
            Some(Target::Blank(k)) => self.linked_tab(h, k).and_then(|l| l.editor()),
            None => None,
        };
        if let Some(editor) = editor {
            editor.update(cx, |e, cx| e.focus(w, cx));
        } else {
            w.blur(cx);
        }
    }
    pub(super) fn can_cycle_rail(&self, h: AnyWindowHandle) -> bool {
        if let Some(rail) = self
            .window_mentions
            .get(&h.window_id())
            .filter(|r| r.visible)
        {
            self.adjacent_right_tab(rail.kind, true, |kind| self.rail_enabled(kind))
                .is_some()
        } else {
            self.has_rail()
        }
    }

    pub(super) fn rail_command(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        if !self.module_available(&cmd)
            || !self.has_window(h)
            || !self.has_rail()
            || self.move_progress.is_some()
        {
            return;
        }
        let current = Target::current(self, h)
            .and_then(|target| target.note(self, h))
            .map(|(t, _)| t.e.entity_id());
        let default_kind = self.default_rail();
        if let Cmd::CycleRight(forward) = cmd
            && let Some(r) = self
                .window_mentions
                .get(&h.window_id())
                .filter(|r| r.visible)
        {
            if let Some(kind) =
                self.adjacent_right_tab(r.kind, forward, |kind| self.rail_enabled(kind))
            {
                self.select_rail(h, r.id(), kind, w, cx);
            }
            return;
        }
        let rail = self
            .window_mentions
            .entry(h.window_id())
            .or_insert_with(|| Rail {
                window: h,
                tags: None,
                pin: None,
                visible: false,
                kind: default_kind,
                index: references::Index::new(w, cx, Default::default(), None),
                panel: backlinks::Panel::new(w, cx),
                suggestions: None,
                jump: Arc::new(()),
                error: None,
            });
        if rail.panel.filter.read(cx).is_composing() || rail.index.input.read(cx).is_composing() {
            return;
        }
        rail.jump = Arc::new(());
        rail.error = None;
        match cmd {
            Cmd::CycleRight(_) => rail.visible = true,
            Cmd::ToggleRight => {
                rail.visible = !rail.visible;
                if !rail.visible {
                    rail.panel.reset();
                    rail.suggestions = None;
                    self.focus_window_note(w, cx);
                }
            }
            Cmd::LinkedBacklinks => {
                rail.pin = current;
                rail.visible = true;
                rail.switch(RightTab::Backlinks);
            }
            Cmd::Tags => {
                rail.visible = true;
                rail.switch(RightTab::Tags);
            }
            Cmd::Backlinks
            | Cmd::Unlinked
            | Cmd::Outline
            | Cmd::Footnotes
            | Cmd::Properties
            | Cmd::Outgoing => {
                rail.visible = true;
                rail.pin = None;
                rail.switch(match cmd {
                    Cmd::Properties => RightTab::Properties,
                    Cmd::Outline => RightTab::Outline,
                    Cmd::Footnotes => RightTab::Footnotes,
                    Cmd::Outgoing => RightTab::Outgoing,
                    Cmd::Unlinked => RightTab::Mentions,
                    _ => RightTab::Backlinks,
                });
            }
            _ => return,
        }
        self.watch_backlinks(cx);
        cx.notify();
    }

    fn select_rail(
        &mut self,
        h: AnyWindowHandle,
        id: EntityId,
        kind: RightTab,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.move_progress.is_some() || !self.rail_enabled(kind) {
            return;
        }
        let focused = self.rail_focused(w, cx);
        if let Some(r) = self
            .window_mentions
            .get_mut(&h.window_id())
            .filter(|r| r.id() == id)
        {
            if r.panel.filter.read(cx).is_composing() || r.index.input.read(cx).is_composing() {
                return;
            }
            if r.kind == kind {
                return;
            }
            r.switch(kind);
            if focused {
                self.focus_window_note(w, cx);
            }
            self.watch_backlinks(cx);
            cx.notify();
        }
    }

    pub(super) fn mention_rail(
        &self,
        h: AnyWindowHandle,
        host: AnyWindowHandle,
        reader: Option<&reader::Reader>,
        query: &str,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let rail = self
            .window_mentions
            .get(&h.window_id())
            .filter(|r| r.visible && self.rail_enabled(r.kind))?;
        let id = rail.id();
        let source = rail.source(self);
        let note = source.map(|t| t.e.entity_id());
        let pinned = rail.pin.is_some() && rail.pin == note;
        let hover = self.selected();
        let accent = self.accent();
        let button = move |key: &'static str, label: &'static str| {
            div()
                .id(key)
                .role(Role::Button)
                .cursor_pointer()
                .rounded_sm()
                .px_1()
                .py_1()
                .hover(move |b| b.bg(hover))
                .child(label)
        };
        let tabs = self.right_header(
            rail.kind,
            |kind| self.rail_enabled(kind),
            move |d, kind, w, cx| d.select_rail(h, id, kind, w, cx),
            cx,
        );
        let header = div()
            .flex()
            .items_center()
            .gap_1()
            .justify_end()
            .when_some(note.filter(|_| rail.kind != RightTab::Tags), |row, note| {
                row.child(
                    button(
                        "refs-pin",
                        if pinned {
                            "Открепить"
                        } else {
                            "Закрепить"
                        },
                    )
                    .on_click(cx.listener(move |d, _, _, cx| {
                        if !d
                            .rail_by_id(id)
                            .and_then(|r| r.source(d))
                            .is_some_and(|t| t.e.entity_id() == note)
                        {
                            return;
                        }
                        if let Some(r) = d.window_mentions.get_mut(&h.window_id()) {
                            r.set_pin((!pinned).then_some(note));
                        }
                        d.watch_backlinks(cx);
                        cx.notify();
                    })),
                )
            })
            .child(
                button("refs-close", "×")
                    .aria_label("Закрыть правую панель")
                    .on_click(cx.listener(|d, _, w, cx| d.rail_command(Cmd::ToggleRight, w, cx))),
            );
        let mut body = div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .w(px(310.))
            .max_w(relative(0.39))
            .border_l_1()
            .border_color(hover)
            .bg(self.panel())
            .p_2()
            .text_xs()
            .gap_1()
            .child(tabs)
            .child(header);
        if rail.kind == RightTab::Tags {
            if let Some(panel) = &self.tags {
                body = body.child(
                    div()
                        .id(("window-tags", id))
                        .min_h_0()
                        .flex_1()
                        .overflow_y_scroll()
                        .child(self.tag_view(panel, Some(h.window_id()), query, cx)),
                );
            }
        } else if let Some(t) = source {
            let path = t.n.path.clone();
            body = body.child(div().truncate().text_color(accent).child(path.clone()));
            if !rail.is_mentions() {
                body = body.child(self.reference_view(h, host, rail, t, reader, cx));
            } else if rail.panel.target == path {
                if let Some(error) = &rail.error {
                    body = body.child(div().child(error.clone()));
                }
                body = body.child(
                    div()
                        .id(("window-refs", id))
                        .min_h_0()
                        .flex_1()
                        .overflow_y_scroll()
                        .child(self.mentions_at(Some(id), &rail.panel, Some(host), cx)),
                );
            } else {
                body = body.child("Обновление ссылок…");
            }
        } else {
            body = body.child("Откройте заметку для просмотра ссылок");
        }
        Some(body.into_any_element())
    }
}

impl Desk {
    pub(crate) fn open_rail_hit(
        &mut self,
        host: AnyWindowHandle,
        id: EntityId,
        stamp: Arc<()>,
        path: String,
        hit: Option<vault::SearchHit>,
        duplicate: bool,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let Some(target) = Target::current(self, h) else {
            return;
        };
        let serial = match target {
            Target::Blank(k) => self.linked_tab(h, k).map(|l| l.visit_id),
            _ => None,
        };
        let Some(rail) = self.rail_by_id(id) else {
            return;
        };
        if rail.window != h
            || !rail.visible
            || self.jump_busy(cx)
            || !Arc::ptr_eq(&stamp, &rail.panel.stamp)
            || rail.panel.filter.read(cx).is_composing()
        {
            return;
        }
        let Some(source) = rail
            .source(self)
            .filter(|t| t.n.path == rail.panel.target)
            .map(|t| t.e.entity_id())
        else {
            return;
        };
        let task = hit
            .as_ref()
            .filter(|_| self.v.contains_note(&path))
            .map(|hit| WindowHit::start(self, path.clone(), hit.clone(), cx));
        let token = Arc::new(());
        let Some(rail) = self.window_mentions.get_mut(&h.window_id()) else {
            return;
        };
        rail.jump = token.clone();
        rail.error = None;
        let focus = w.focused(cx);
        let vault = Arc::downgrade(&self.v);
        cx.spawn(async move |this,cx|{
            let checked=match task {Some(job)=>Some(job.await),None=>None};
            let _=host.update(cx,|_,main,cx|{
                let _=this.update(cx,|d,cx|{
                    let Some(rail)=d.rail_by_id(id) else{return;};
                    if !vault.ptr_eq(&Arc::downgrade(&d.v)) || !rail.is_mentions() || !rail.visible || !d.workspace.backlinks || !d.has_window(h) || d.jump_busy(cx)
                        || d.rename.is_some() || d.picker.is_some() || d.deleting.is_some()
                        || !Arc::ptr_eq(&token,&rail.jump)||!Arc::ptr_eq(&stamp,&rail.panel.stamp)
                        || rail.panel.filter.read(cx).is_composing()
                        || !rail.source(d).is_some_and(|t|t.e.entity_id()==source && t.n.path==rail.panel.target)
                        || Target::current(d,h)!=Some(target)
                        || matches!(target,Target::Blank(k) if d.linked_tab(h,k).map(|l|l.visit_id)!=serial)
                        || !h.update(cx,|_,win,cx|win.is_window_active() && win.focused(cx)==focus).unwrap_or(false)
                    {return;}
                    let result=search::open_result(d,h,path,hit,checked,duplicate,false,main,cx);
                    if let Err(message)=result && let Some(r)=d.window_mentions.get_mut(&h.window_id()){
                        r.error=Some(message);
                    }
                    cx.notify();
                });
            });
        }).detach();
    }
}
