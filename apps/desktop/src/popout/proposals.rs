use super::*;
use crate::search_panel::SearchOpen;
use palette::Target;
use suggestions::Op;

// Bind an action to both the rendered source buffer and the page of suggestions.
// The same editor can have several read-only views, including in its own window.
#[derive(Clone)]
struct Page {
    window: AnyWindowHandle,
    source: Arc<()>,
    list: Arc<()>,
    stamp: Option<Arc<()>>,
}
impl Page {
    fn current<'a>(&self, d: &'a Desk, cx: &App) -> Option<&'a Tab> {
        let r = d.window_mentions.get(&self.window.window_id())?;
        let index = &r.index[RightTab::Outgoing];
        if !r.shows(RightTab::Outgoing)
            || !d.has_window(self.window)
            || !Arc::ptr_eq(&self.list, &index.list_stamp)
            || index.input.read(cx).is_composing()
        {
            return None;
        }
        let tab = d.rail_source(self.window, &self.source, cx)?;
        match (&self.stamp, &r.suggestions) {
            (None, None) => Some(tab),
            (Some(stamp), Some(p))
                if Arc::ptr_eq(stamp, &p.stamp()) && p.valid_buffer(d, tab, cx) =>
            {
                Some(tab)
            }
            _ => None,
        }
    }

    fn check_editor(&self, t: &Tab, w: &Window, cx: &App) -> vault::Result<Entity<Popout>> {
        let view = Root::read(w, cx)
            .view()
            .clone()
            .downcast::<Popout>()
            .map_err(|_| "Окно закрыто")?;
        let p = view.read(cx);
        let id = t.e.entity_id();
        if p.id != Some(id)
            || p.blank.active.is_some()
            || p.palette.is_some()
            || p.blank.quick.is_some()
            || p.field_sheet.is_some()
            || p.link_choice.is_some()
            || p.picture.is_some()
            || p.search.input.read(cx).is_composing()
            || p.readers.get(&id).is_some_and(|r| {
                r.loading || r.error.is_some() || r.after_task.is_some() || r.revision != t.n.rev
            })
        {
            return Err("Завершите ввод и дождитесь обновления страницы".into());
        }
        Ok(view)
    }

    fn writable(&self, d: &Desk, t: &Tab, cx: &App) -> bool {
        self.editable(d, t, cx) && t.e.read(cx).committed_text() == t.n.text.as_str()
    }

    fn draft_editable(&self, d: &Desk, t: &Tab, cx: &App) -> bool {
        self.editable(d, t, cx)
            && !t.reading
            && !t.picture_paste.pending()
            && t.e.read(cx).committed_text() != t.n.text.as_str()
    }

    fn editable(&self, d: &Desk, t: &Tab, cx: &App) -> bool {
        Target::current(d, self.window) == Some(Target::Editor(t.e.entity_id()))
            && t.in_window(self.window)
            && !t.opening
            && t.conflict.is_none()
            && t.e.read(cx).is_editable()
            && !t.e.read(cx).is_composing()
    }
}
impl Desk {
    pub(super) fn window_suggestions(
        &self,
        h: AnyWindowHandle,
        host: AnyWindowHandle,
        r: &mentions::Rail,
        t: &Tab,
        token: &Arc<()>,
        cx: &Context<Self>,
    ) -> Div {
        let page = Page {
            window: h,
            source: token.clone(),
            list: r.index[RightTab::Outgoing].list_stamp.clone(),
            stamp: r.suggestions.as_ref().map(|p| p.stamp()),
        };
        let writable = page.writable(self, t, cx) || page.draft_editable(self, t, cx);
        let hover = self.chrome_hover();
        let mut view = self.render_suggestions(
            &r.index[RightTab::Outgoing].scroll,
            r.suggestions.as_ref(),
            writable,
            |id, label, cmd| {
                let page = page.clone();
                let button = div().id(id);
                let button = if matches!(&cmd, Cmd::Suggest(Op::Search)) && r.suggestions.is_none()
                {
                    crate::tree_style::Style::new(self).heading(button, label, true)
                } else if let Cmd::LinkSource(_, hit) = &cmd {
                    button
                        .role(Role::Button)
                        .aria_label(label)
                        .min_w_0()
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .rounded_sm()
                        .px_2()
                        .py_1()
                        .whitespace_normal()
                        .child(self.link_excerpt(hit))
                } else if let Cmd::Suggest(Op::Fold(next)) = &cmd {
                    crate::tree_style::Style::new(self).heading(button, label, !*next)
                } else {
                    button
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .min_w_0()
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .rounded_sm()
                        .px_2()
                        .py_1()
                        .child(label)
                };
                let button = self.suggestion_link_control(button, &cmd, r.suggestions.as_ref());
                let button = self.suggestion_preview_button(
                    button,
                    &cmd,
                    r.suggestions.as_ref(),
                    Some(h),
                    cx,
                );
                let navigation = matches!(&cmd, Cmd::Open(_) | Cmd::LinkSource(..));
                let source = matches!(&cmd, Cmd::LinkSource(..));
                let desk = cx.weak_entity();
                let group = Arc::downgrade(&self.main_links[0].group);
                let invoke =
                    std::rc::Rc::new(move |opening: SearchOpen, w: &mut Window, cx: &mut App| {
                        let _ = desk.update(cx, |d, cx| {
                            if d.mcp_dialog_open()
                                || cx.has_active_drag()
                                || d.jump_busy(cx)
                                || (matches!(opening, SearchOpen::Place(_))
                                    && !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group)))
                            {
                                return;
                            }
                            let result = d.window_suggestion_action(
                                &page,
                                host,
                                cmd.clone(),
                                opening,
                                w,
                                cx,
                            );
                            if let Some(rail) = d.window_mentions.get_mut(&h.window_id()) {
                                rail.error = result.err();
                            }
                            cx.notify();
                        });
                    });
                let click = invoke.clone();
                let button = button.on_click(move |e: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    click(crate::sidebar::link_menu::source_open(e.modifiers()), w, cx);
                });
                if navigation {
                    crate::sidebar::link_menu::suggestion_menu(
                        button,
                        self.appearance.language,
                        source,
                        move |opening, w, cx| invoke(opening, w, cx),
                    )
                } else {
                    button.into_any_element()
                }
            },
        );
        if !writable
            && r.suggestions
                .as_ref()
                .is_some_and(|p| !p.folded() && !p.draft)
        {
            view = view.child(div().text_color(self.accent()).child(
                self.appearance.language.text(
                    "Чтобы добавить ссылку, откройте исходную вкладку и сохраните изменения",
                    "To add a link, open the source tab and save your changes",
                ),
            ));
        }
        view
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn window_suggestion_key(
        &mut self,
        host: AnyWindowHandle,
        source: Arc<()>,
        stamp: Arc<()>,
        cmd: Cmd,
        modifiers: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let window = w.window_handle();
        let Some(rail) = self.window_mentions.get(&window.window_id()) else {
            return;
        };
        let page = Page {
            window,
            list: rail.index[RightTab::Outgoing].list_stamp.clone(),
            source,
            stamp: Some(stamp),
        };
        let desk = cx.weak_entity();
        // The key handler holds Popout. Release it before reading or updating that view.
        w.defer(cx, move |w, cx| {
            let _ = desk.update(cx, |d, cx| {
                let Some(r) = d.window_mentions.get(&window.window_id()) else {
                    return;
                };
                if r.focused_reference(w, cx) != Some(RightTab::Outgoing)
                    || d.jump_busy(cx)
                    || cx.has_active_drag()
                    || page.current(d, cx).is_none()
                {
                    return;
                }
                let result = d.window_suggestion_action(
                    &page,
                    host,
                    cmd,
                    crate::sidebar::link_menu::source_open(modifiers),
                    w,
                    cx,
                );
                if let Some(r) = d.window_mentions.get_mut(&window.window_id()) {
                    r.error = result.err();
                }
                cx.notify();
            });
        });
    }

    fn window_suggestion_action(
        &mut self,
        page: &Page,
        host: AnyWindowHandle,
        cmd: Cmd,
        opening: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let h = w.window_handle();
        if h != page.window {
            return Err("Окно изменилось".into());
        }
        let key = h.window_id();
        let t = page.current(self, cx).ok_or("Обновите список упоминаний")?;
        match cmd {
            Cmd::Suggest(Op::Close) => {
                let rail = self.window_mentions.get_mut(&key).unwrap();
                rail.index[RightTab::Outgoing].parked_suggestions = None;
                rail.suggestions = None;
            }
            Cmd::Suggest(Op::Search) => {
                let anchor = self.window_mentions[&key]
                    .suggestions
                    .as_ref()
                    .and_then(|p| p.anchor());
                let panel = self.start_suggestions(t, Some(key), anchor, cx)?;
                let rail = self.window_mentions.get_mut(&key).unwrap();
                rail.index[RightTab::Outgoing].parked_suggestions = None;
                rail.suggestions = Some(panel);
            }
            Cmd::Suggest(Op::Fold(folded)) => {
                self.window_mentions
                    .get_mut(&key)
                    .and_then(|r| r.suggestions.as_mut())
                    .ok_or("Обновите список упоминаний")?
                    .fold(folded);
            }
            Cmd::Suggest(Op::Select(index)) => {
                self.window_mentions
                    .get_mut(&key)
                    .and_then(|r| r.suggestions.as_mut())
                    .ok_or("Обновите список упоминаний")?
                    .select(index)?;
            }
            Cmd::Suggest(Op::Issues(page, stamp)) => {
                self.window_mentions
                    .get_mut(&key)
                    .and_then(|r| r.suggestions.as_mut())
                    .ok_or("Обновите список упоминаний")?
                    .show_issues(page, &stamp)?;
            }
            Cmd::Suggest(Op::Page(offset)) => {
                if let Some(panel) = self
                    .window_mentions
                    .get_mut(&key)
                    .and_then(|r| r.suggestions.as_mut())
                {
                    panel.page(offset);
                }
            }
            Cmd::LinkSource(path, hit) => {
                if path != t.n.path {
                    return Err("Заметка изменилась".into());
                }
                let range = hit
                    .selection_in(&t.e.read(cx).value())
                    .ok_or("Обновите список упоминаний")?;
                if let SearchOpen::Place(place) = opening {
                    let stamp = page.stamp.clone().ok_or("Обновите список упоминаний")?;
                    self.rail_place_source(h, page.source.clone(), range, place, Some(stamp), cx);
                } else {
                    self.rail_position(
                        h,
                        page.source.clone(),
                        hit.row,
                        range,
                        opening == SearchOpen::Duplicate,
                        cx,
                    );
                }
            }
            Cmd::Open(path) => {
                let desk = cx.weak_entity();
                let page = page.clone();
                let target = Target::current(self, h);
                let group = Arc::downgrade(&self.main_links[0].group);
                cx.defer(move |cx| {
                    let _ = host.update(cx, |_, main, cx| {
                        let _ = desk.update(cx, |d, cx| {
                            if page.current(d, cx).is_none()
                                || Target::current(d, h) != target
                                || (matches!(opening, SearchOpen::Place(_))
                                    && !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group)))
                                || d.mcp_dialog_open()
                                || cx.has_active_drag()
                                || d.jump_busy(cx)
                                || d.rename.is_some()
                                || d.deleting.is_some()
                                || d.picker.is_some()
                            {
                                return;
                            }
                            let result = if !d.v.contains_note(&path) {
                                Err(d
                                    .appearance
                                    .language
                                    .text(
                                        "Цель недоступна · обновите упоминания",
                                        "Target unavailable. Refresh mentions",
                                    )
                                    .into())
                            } else if matches!(opening, SearchOpen::Place(_)) {
                                let result = d.open_suggested_note(path, opening, main, cx);
                                if result.is_ok()
                                    && matches!(
                                        opening,
                                        SearchOpen::Place(
                                            crate::search_panel::SearchPlace::Split { .. }
                                        )
                                    )
                                {
                                    main.activate_window();
                                }
                                result
                            } else {
                                search::open_result(
                                    d,
                                    h,
                                    path,
                                    None,
                                    None,
                                    opening == SearchOpen::Duplicate,
                                    false,
                                    main,
                                    cx,
                                )
                            };
                            if let Some(r) = d.window_mentions.get_mut(&key) {
                                r.error = result.err();
                            }
                            cx.notify();
                        });
                    });
                });
            }
            Cmd::Suggest(
                op @ (Op::Preview(..)
                | Op::Review(..)
                | Op::FocusBatch(..)
                | Op::IncludeBatch(..)
                | Op::ChooseBatch(..)),
            ) => {
                if matches!(op, Op::Preview(..)) && !page.writable(self, t, cx) {
                    return Err("Сохраните заметку".into());
                }
                self.window_mentions
                    .get_mut(&key)
                    .and_then(|r| r.suggestions.as_mut())
                    .ok_or("Обновите список упоминаний")?
                    .batch_action(op, &self.v, self.workspace.links)?;
            }
            Cmd::Suggest(op @ (Op::Link(..) | Op::DraftLink(..))) => {
                let (i, stamp, batch, draft) = match op {
                    Op::Link(i, stamp, batch) => (i, stamp, batch, false),
                    Op::DraftLink(i, stamp) => (i, stamp, false, true),
                    _ => unreachable!(),
                };
                let allowed = if draft {
                    page.draft_editable(self, t, cx)
                } else {
                    page.writable(self, t, cx)
                };
                if !allowed
                    || self.jump_busy(cx)
                    || self.rename.is_some()
                    || self.deleting.is_some()
                    || self.picker.is_some()
                    || self.window_slides.contains_key(&key)
                {
                    return Err("Вернитесь в исходную вкладку и сохраните изменения".into());
                }
                let view = page.check_editor(t, w, cx)?;
                let id = t.e.entity_id();
                if draft {
                    let panel = self.window_mentions[&key]
                        .suggestions
                        .as_ref()
                        .ok_or("Обновите упоминания")?;
                    let job = panel.prepare_draft(self, t, i, &stamp, Some(key), cx)?;
                    let page = page.clone();
                    self.queue_draft(job, w, cx, move |desk, w, cx| {
                        !desk.window_slides.contains_key(&key)
                            && page.current(desk, cx).is_some_and(|t| {
                                page.draft_editable(desk, t, cx)
                                    && page.check_editor(t, w, cx).is_ok()
                            })
                    });
                    return Ok(());
                }
                let source = t.n.path.clone();
                let (target, hits) = self.window_mentions[&key]
                    .suggestions
                    .as_ref()
                    .ok_or("Обновите список упоминаний")?
                    .for_save(i, &stamp, batch, self.workspace.links)?;
                let saved = self.apply_mentions(&source, &target, &hits, w, cx)?;
                self.resume_suggestions(
                    Some(h),
                    &source,
                    &target,
                    hits[0].source_span().start,
                    saved,
                    cx,
                );
                view.update(cx, |p, cx| {
                    p.card_history = None;
                    if let Some(r) = p.readers.get_mut(&id) {
                        r.section = None;
                        r.history = Default::default();
                    }
                    cx.notify();
                });
            }
            _ => return Err("Действие недоступно".into()),
        }
        Ok(())
    }
}

impl Desk {
    pub(crate) fn window_suggestions_mcp(
        &mut self,
        session: &mut crate::mcp_session::references::Session,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use crate::suggestions::mcp::{Request, State, suggestion_reply};
        let h = w.window_handle();
        if self.jump_busy(cx) || cx.has_active_drag() {
            return Err("Finish current operation first");
        }
        let source = self
            .suggestion_source(h, cx)
            .ok_or("Open outgoing and finish composing first")?;
        let rail = self
            .window_mentions
            .get(&h.window_id())
            .ok_or("Window closed")?;
        let page = Page {
            window: h,
            source: source.clone(),
            list: rail.index[RightTab::Outgoing].list_stamp.clone(),
            stamp: rail.suggestions.as_ref().map(|p| p.stamp()),
        };
        let t = page
            .current(self, cx)
            .ok_or("Wait for outgoing links to refresh")?;
        let state = State {
            window: Some(h.window_id()),
            draft_editable: page.draft_editable(self, t, cx),
            draft: t.e.read(cx).committed_text() != t.n.text.as_str(),
            tab: t,
            source: &page.list,
            panel: rail.suggestions.as_ref(),
            writable: page.writable(self, t, cx),
            active: self.window_tab(h).map(|t| t.e.entity_id()),
        };
        match self.suggestion_request(session, state, name, a)? {
            Request::Read(value) => Ok(value),
            Request::Preview(path, row, stamp) => self.agent_search_preview(
                path,
                row,
                crate::preview::SearchSource::Suggestion(stamp, Some(h)),
                w,
                cx,
            ),
            Request::Run(cmd, opening) => {
                let host = Root::read(w, cx)
                    .view()
                    .clone()
                    .downcast::<Popout>()
                    .map_err(|_| "Window closed")?
                    .read(cx)
                    .owner;
                let writing = matches!(&cmd, Cmd::Suggest(Op::Link(..)));
                let drafting = matches!(&cmd, Cmd::Suggest(Op::DraftLink(..)));
                let result = self.window_suggestion_action(&page, host, cmd, opening, w, cx);
                if let Some(rail) = self.window_mentions.get_mut(&h.window_id()) {
                    rail.error = result.as_ref().err().cloned()
                }
                cx.notify();
                suggestion_reply(
                    result,
                    writing,
                    drafting
                        .then(|| self.draft_checks.get(&Some(h.window_id())))
                        .flatten(),
                    self.window_tab(h),
                    self.window_mentions
                        .get(&h.window_id())
                        .is_some_and(|r| r.suggestions.is_some()),
                )
            }
        }
    }
}
