use super::*;
use gpui_component::input::Rope;
use mentions::Rail;
use palette::Target;
use ropey::{LineType, extra::esoterica::ropes_are_instances};

pub(crate) const PAGE: usize = 100;
const EXCERPTS: usize = 12;

struct Source {
    id: EntityId,
    path: String,
    revision: String,
    saved_outline: bool,
    text: Rope,
    kind: RightTab,
    token: Arc<()>,
}
impl Source {
    fn matches(&self, t: &Tab, kind: RightTab, cx: &App) -> bool {
        self.kind == kind
            && self.id == t.e.entity_id()
            && self.path == t.n.path
            && if kind == RightTab::Properties {
                t.property_snapshot(&self.revision, &self.text, t.e.read(cx).committed_text())
            } else {
                (kind != RightTab::Outline || self.revision == t.n.rev)
                    && ropes_are_instances(&self.text, t.e.read(cx).committed_text())
            }
    }
}
mod notes;
mod properties;
enum Parsed {
    Properties(vault::Result<Vec<vault::properties::Field>>),
    Footnotes(crate::footnotes::rows::Entries),
    Outline(Vec<vault::Heading>),
    Links(String, Vec<vault::Outgoing>),
}
pub(super) struct Index {
    pub(super) input: Entity<InputState>,
    filters: [Entity<InputState>; 4],
    fields: Option<std::rc::Rc<fields::Snapshot>>,
    notes: crate::footnotes::rows::Entries,
    source: Option<Source>,
    tree: outline::Tree,
    parked: Option<vault::WindowOutline>,
    reordered: Option<(Rope, vault::SectionOrder)>,
    links: Vec<vault::Outgoing>,
    text: String,
    enter: Option<sidebar::Enter>,
    pending: Option<Task<()>>,
    subscription: Option<Subscription>,
    limit: usize,
    expanded: Option<(usize, usize)>,
    scroll: ScrollHandle,
}
impl Index {
    pub(super) fn new(
        w: &mut Window,
        cx: &mut Context<Desk>,
        filters: [String; 4],
        parked: Option<vault::WindowOutline>,
    ) -> Self {
        let [headings, links, notes, fields] = filters;
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Найти заголовок")
                .default_value(headings)
        });
        let alternate = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Найти ссылку")
                .default_value(links)
        });
        let footnotes = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Найти сноску")
                .default_value(notes)
        });
        let properties = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Найти свойство или значение")
                .default_value(fields)
        });
        for field in [&input, &alternate, &footnotes, &properties] {
            cx.subscribe(field, |d, q, ev: &gpui_component::input::InputEvent, cx| {
                if matches!(ev, gpui_component::input::InputEvent::Change)
                    && let Some(r) = d.window_mentions.values_mut().find(|r| r.index.input == q)
                {
                    r.index.reset_list();
                    cx.notify();
                }
            })
            .detach();
        }
        Self {
            filters: [input.clone(), alternate, footnotes, properties],
            fields: None,
            input,
            notes: Default::default(),
            source: None,
            tree: Default::default(),
            parked,
            reordered: None,
            links: vec![],
            text: String::new(),
            enter: None,
            pending: None,
            subscription: None,
            limit: PAGE,
            expanded: None,
            scroll: ScrollHandle::new(),
        }
    }
    pub(super) fn filters(&self, cx: &App) -> [String; 4] {
        self.filters
            .each_ref()
            .map(|q| q.read(cx).value().to_string())
    }
    fn active_outline(&self, desk: Option<&Desk>) -> Option<vault::WindowOutline> {
        let s = self.source.as_ref()?;
        if self.pending.is_some() || s.kind != RightTab::Outline || self.input != self.filters[0] {
            return None;
        }
        // save_session may have just committed this buffer, before the next render.
        // Never attach indices from a different buffer to the new revision.
        let revision = if s.saved_outline {
            &s.revision
        } else {
            let t = desk?.link_source(s.id)?;
            if s.path != t.n.path || s.text != t.n.text.as_str() {
                return None;
            }
            &t.n.rev
        };
        Some(vault::WindowOutline {
            follow_paused: !self.tree.following(),
            start: self.tree.page_start(),
            path: s.path.clone(),
            revision: revision.clone(),
            folded: self
                .tree
                .folded
                .iter()
                .copied()
                .take(vault::OutlineState::MAX_FOLDS)
                .collect(),
            limit: self.limit.min(vault::OutlineState::MAX_ROWS),
            scroll_y: (f32::from(-self.scroll.offset().y).round() as u32)
                .min(vault::OutlineState::MAX_SCROLL),
        })
    }
    pub(super) fn snapshot_outline(&self, desk: &Desk) -> Option<vault::WindowOutline> {
        self.active_outline(Some(desk))
            .or_else(|| self.parked.clone())
    }
    fn park_outline(&mut self) {
        if let Some(state) = self.active_outline(None) {
            self.parked = Some(state);
        }
    }
    pub(super) fn select_filter(&mut self, kind: RightTab) {
        let key = match kind {
            RightTab::Outline => 0,
            RightTab::Outgoing => 1,
            RightTab::Footnotes => 2,
            RightTab::Properties => 3,
            _ => return,
        };
        if self.input != self.filters[key] {
            self.park_outline();
            self.input = self.filters[key].clone();
            self.reset_list();
        }
    }
    fn reset_list(&mut self) {
        self.limit = PAGE;
        self.expanded = None;
        self.scroll = ScrollHandle::new();
    }
    fn clear(&mut self) {
        self.park_outline();
        self.enter = None;
        self.source = None;
        self.pending = None;
        self.subscription = None;
        self.text = String::new();
        self.links = Vec::new();
        self.notes = Default::default();
        self.fields = None;
        self.tree = Default::default();
        self.reordered = None;
        self.reset_list();
    }
    pub(super) fn focused(&self, w: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(w)
    }
    fn filter(&self, cx: &App) -> String {
        self.input.read(cx).value().trim().to_lowercase()
    }
    fn outgoing<'a>(
        &'a self,
        query: &'a str,
    ) -> impl Iterator<Item = (usize, &'a vault::Outgoing)> {
        self.links.iter().enumerate().filter(move |(_, l)| {
            query.is_empty()
                || l.target.to_lowercase().contains(query)
                || l.label.to_lowercase().contains(query)
        })
    }
}

impl Desk {
    pub(super) fn sync_rail_index(&mut self, w: &Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        let key = h.window_id();
        let Some(rail) = self.window_mentions.get(&key) else {
            return;
        };
        if !self.rail_enabled(rail.kind) {
            if !self.has_rail() {
                self.window_mentions.remove(&key);
                return;
            }
            let kind = self.default_rail();
            self.window_mentions.get_mut(&key).unwrap().switch(kind);
        }
        let rail = &self.window_mentions[&key];
        if let Some(p) = rail.suggestions.as_ref()
            && (!rail.visible
                || rail.kind != RightTab::Outgoing
                || !rail.source(self).is_some_and(|t| {
                    p.matches(self, t)
                        && rail
                            .index
                            .source
                            .as_ref()
                            .is_some_and(|s| s.matches(t, rail.kind, cx))
                }))
        {
            self.window_mentions.get_mut(&key).unwrap().suggestions = None;
        }
        let rail = &self.window_mentions[&key];
        let kind = rail.kind;
        let Some(t) = rail
            .source(self)
            .filter(|_| rail.visible && !rail.is_mentions() && rail.kind != RightTab::Tags)
        else {
            if rail.index.source.is_some() {
                self.window_mentions.get_mut(&key).unwrap().index.clear();
            }
            return;
        };
        if rail
            .index
            .source
            .as_ref()
            .is_some_and(|s| s.matches(t, kind, cx))
        {
            let index = &rail.index;
            if kind == RightTab::Outline
                && cx.has_active_drag()
                && outline::dragging(t.e.entity_id(), w, cx)
                && index.scroll.max_offset().y > px(0.)
                && index.scroll.max_offset().y + index.scroll.offset().y < px(120.)
                && index
                    .tree
                    .visible_from("", index.tree.page_start())
                    .nth(index.limit)
                    .is_some()
            {
                self.window_mentions.get_mut(&key).unwrap().index.limit += PAGE;
            }
            return;
        }
        let editor = t.e.clone();
        let text = editor.read(cx).committed_text().clone();
        let source = Source {
            id: editor.entity_id(),
            path: t.n.path.clone(),
            revision: t.n.rev.clone(),
            saved_outline: kind == RightTab::Outline && text == t.n.text.as_str(),
            text: text.clone(),
            kind,
            token: Arc::new(()),
        };
        let token = Arc::downgrade(&source.token);
        let r = self.window_mentions.get_mut(&key).unwrap();
        r.error = None;
        let index = &mut r.index;
        index.select_filter(kind);
        if !index.source.as_ref().is_some_and(|s| s.id == source.id) {
            index.clear();
            index.subscription = Some(cx.observe(&editor, |_, _, cx| cx.notify()));
        }
        index.enter = None;
        index.source = Some(source);
        index.expanded = None;
        index.links.clear();
        index.notes = Default::default();
        index.fields = None;
        index.text = String::new();
        index.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(90))
                .await;
            if token.strong_count() == 0 {
                return;
            }
            let parsed = cx
                .background_executor()
                .spawn(async move {
                    if kind == RightTab::Properties {
                        return Parsed::Properties(vault::properties::preview_fields(
                            &crate::properties::yaml_prefix(&text),
                        ));
                    }
                    let text = text.to_string();
                    if kind == RightTab::Outline {
                        Parsed::Outline(vault::outline(&text))
                    } else if kind == RightTab::Footnotes {
                        Parsed::Footnotes(crate::footnotes::rows::parse(&text))
                    } else {
                        let links = vault::outgoing(&text);
                        Parsed::Links(text, links)
                    }
                })
                .await;
            let _ = this.update(cx, |d, cx| {
                let Some(r) = d.window_mentions.get_mut(&key) else {
                    return;
                };
                let index = &mut r.index;
                let Some(s) = index
                    .source
                    .as_ref()
                    .filter(|s| token.ptr_eq(&Arc::downgrade(&s.token)))
                else {
                    return;
                };
                match parsed {
                    Parsed::Properties(rows) => {
                        index.fields = Some(fields::Snapshot::from_rail(
                            s.id,
                            s.path.clone(),
                            s.revision.clone(),
                            s.text.clone(),
                            s.token.clone(),
                            rows,
                        ))
                    }
                    Parsed::Footnotes(rows) => index.notes = rows,
                    Parsed::Outline(rows) => {
                        if let Some((_, order)) = index
                            .reordered
                            .take()
                            .filter(|(text, _)| ropes_are_instances(text, &s.text))
                        {
                            index.tree.install_reordered(rows, order);
                        } else {
                            index.tree.install_buffer(rows);
                            if let Some(saved) = index.parked.take()
                                && s.saved_outline
                                && saved.path == s.path
                                && saved.revision == s.revision
                                && saved.folded.iter().all(|&i| index.tree.parent(i))
                            {
                                index.tree.folded = saved.folded.into_iter().collect();
                                index.tree.restore_start(saved.start, saved.follow_paused);
                                index.limit = saved.limit.max(PAGE);
                                index
                                    .scroll
                                    .set_offset(point(px(0.), -px(saved.scroll_y as f32)));
                            }
                        }
                    }
                    Parsed::Links(text, links) => {
                        index.links = links;
                        index.text = text;
                    }
                }
                if let Some(done) = index.pending.take() {
                    done.detach();
                }
                if let Some(enter) = index.enter.take() {
                    enter.dispatch(cx, move |d, input, duplicate, _, cx| {
                        if d.window_mentions.get(&key).is_some_and(|r| {
                            r.index.input == *input
                                && r.index
                                    .source
                                    .as_ref()
                                    .is_some_and(|s| token.ptr_eq(&Arc::downgrade(&s.token)))
                        }) {
                            d.open_first_reference(h, duplicate, cx);
                        }
                    });
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn rail_source(
        &self,
        h: AnyWindowHandle,
        token: &Arc<()>,
        cx: &App,
    ) -> Option<&Tab> {
        let r = self.window_mentions.get(&h.window_id())?;
        let source = r.index.source.as_ref()?;
        let t = r.source(self)?;
        (r.visible
            && self.rail_enabled(r.kind)
            && !r.is_mentions()
            && r.index.pending.is_none()
            && Arc::ptr_eq(token, &source.token)
            && source.matches(t, r.kind, cx)
            && !t.e.read(cx).is_composing()
            && !r.index.input.read(cx).is_composing())
        .then_some(t)
    }
    pub(super) fn rail_position(
        &self,
        h: AnyWindowHandle,
        token: Arc<()>,
        row: u32,
        range: std::ops::Range<usize>,
        duplicate: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = Target::current(self, h) else {
            return;
        };
        let serial = match target {
            Target::Blank(k) => self.linked_tab(h, k).map(|l| l.visit_id),
            _ => None,
        };
        let this = cx.weak_entity();
        cx.defer(move|cx|{
            let _=this.update(cx,|d,cx|{
                if d.jump_busy(cx)||Target::current(d,h)!=Some(target)
                    || matches!(target,Target::Blank(k) if d.linked_tab(h,k).map(|l|l.visit_id)!=serial){return;}
                let Some(t)=d.rail_source(h,&token,cx) else{return;};
                let id=t.e.entity_id();
                let result=d.window_match(h,id,Some((row,range)),duplicate,cx);
                if let Some(r)=d.window_mentions.get_mut(&h.window_id()){r.error=result.err();}
                cx.notify();
            });
        });
    }
    fn rail_link(
        &self,
        h: AnyWindowHandle,
        token: Arc<()>,
        link: String,
        duplicate: bool,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = h.update(cx, |_, w, cx| {
                let Ok(Some(path)) = this.read_with(cx, |d, cx| {
                    if d.jump_busy(cx)
                        || d.rename.is_some()
                        || d.picker.is_some()
                        || d.deleting.is_some()
                    {
                        return None;
                    }
                    d.rail_source(h, &token, cx).map(|t| t.n.path.clone())
                }) else {
                    return;
                };
                let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
                    return;
                };
                let cmd = if duplicate {
                    Cmd::LinkBeside(path, link)
                } else {
                    Cmd::Link(path, link)
                };
                view.update(cx, |p, cx| p.route_from(cmd, None, Some(token), w, cx));
            });
        });
    }
}

fn other(e: &ClickEvent) -> bool {
    e.modifiers().control || e.modifiers().platform
}
impl Desk {
    fn index_action(
        &mut self,
        h: AnyWindowHandle,
        token: &Arc<()>,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Index),
    ) {
        if self.rail_source(h, token, cx).is_some()
            && let Some(r) = self.window_mentions.get_mut(&h.window_id())
        {
            apply(&mut r.index);
            cx.notify();
        }
    }
    pub(super) fn reference_view(
        &self,
        h: AnyWindowHandle,
        host: AnyWindowHandle,
        r: &Rail,
        t: &Tab,
        reader: Option<&reader::Reader>,
        cx: &Context<Self>,
    ) -> Div {
        let index = &r.index;
        let mut body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .child(Input::new(&index.input));
        let Some(s) = index
            .source
            .as_ref()
            .filter(|s| index.pending.is_none() && s.matches(t, r.kind, cx))
        else {
            return body.child("Обновление…");
        };
        if let Some(message) = &r.error {
            body = body.child(message.clone());
        }
        let mut list = div()
            .id(("window-references", r.id()))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&index.scroll);
        let query = index.filter(cx);
        let hover = self.chrome_hover();
        let accent = self.accent();
        let mut count = 0;
        if r.kind == RightTab::Properties {
            let (header, rows, total) =
                self.property_rows(h, index, s, t, reader.is_none(), &query, cx);
            body = body.child(header);
            list = list.children(rows);
            count = total;
        } else if r.kind == RightTab::Footnotes {
            let (buttons, rows, total) =
                self.footnote_rows(h, index, s, reader.is_none(), &query, cx);
            body = body.child(buttons);
            list = list.children(rows);
            count = total;
        } else if r.kind == RightTab::Outline {
            let tree = &index.tree;
            let token = s.token.clone();
            let writable = query.is_empty()
                && Target::current(self, h) == Some(Target::Editor(s.id))
                && t.in_window(h)
                && t.conflict.is_none()
                && !t.opening
                && t.e.read(cx).is_editable()
                && !t.e.read(cx).is_composing()
                && reader.is_none_or(|r| !r.loading && r.error.is_none() && r.revision == t.n.rev)
                && t.e.read(cx).value().as_ref() == t.n.text;
            if writable {
                let motion = tree.motion.clone();
                let scroll = index.scroll.clone();
                let owner = s.id;
                list = list.on_drag_move::<outline::DragHeading>(move |event, w, cx| {
                    if event.bounds.contains(&event.event.position)
                        && outline::dragging(owner, w, cx)
                    {
                        motion.start(&scroll, drag_scroll::Axis::Outline(owner), w);
                    }
                });
            } else if query.is_empty() {
                body = body.child("Для переноса откройте исходную вкладку и сохраните изменения");
            }
            if query.is_empty() && tree.visible("").any(|(i, _)| tree.parent(i)) {
                body = body.child(
                    div()
                        .id("fold-window-outline")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .child(if tree.folded.is_empty() {
                            "Свернуть всё"
                        } else {
                            "Развернуть всё"
                        })
                        .on_click(cx.listener(move |d, _, _, cx| {
                            d.index_action(h, &token, cx, |x| x.tree.toggle(None))
                        })),
                );
            }
            let cursor_row = match Target::current(self, h) {
                Some(Target::Blank(k)) => self
                    .linked_tab(h, k)
                    .filter(|l| l.source == s.id)
                    .and_then(|l| l.editor())
                    .map(|e| e.read(cx).cursor_position().line as usize),
                Some(Target::Editor(id)) if id == s.id => match reader {
                    Some(r) if r.path == s.path => outline::reading_heading_row(&r.scroll, &r.rows),
                    Some(_) => None,
                    None => Some(t.e.read(cx).cursor_position().line as usize),
                },
                _ => None,
            };
            let cursor = cursor_row.and_then(|row| tree.at_row(row));
            let (start, reveal) = tree.follow_page(
                cursor,
                &query,
                index.limit,
                cx.has_active_drag(),
                cursor_row.is_some(),
            );
            if query.is_empty() {
                let stamp = s.token.clone();
                body = body.child(tree.follow_controls(
                    move |desk, action, cx| {
                        desk.index_action(h, &stamp, cx, |index| {
                            index.tree.follow_action(action, index.limit, &index.scroll)
                        })
                    },
                    cx,
                ));
            }
            let hover = self.chrome_hover();
            for (i, heading) in tree.visible_from(&query, start).take(index.limit + 1) {
                count += 1;
                if count > index.limit {
                    break;
                }
                let mut row = div()
                    .flex()
                    .items_center()
                    .ml(px(10. * heading.depth as f32))
                    .when(reveal == Some(i), |d| outline::reveal_row(d, &index.scroll));
                if tree.parent(i) && query.is_empty() {
                    let token = s.token.clone();
                    row = row.child(
                        div()
                            .id(("fold-heading", i))
                            .w(px(18.))
                            .flex_shrink_0()
                            .text_color(self.muted_text())
                            .cursor_pointer()
                            .child(if tree.folded.contains(&i) {
                                "▸"
                            } else {
                                "▾"
                            })
                            .on_click(cx.listener(move |d, _, _, cx| {
                                d.index_action(h, &token, cx, |x| x.tree.toggle(Some(i)))
                            })),
                    );
                } else {
                    row = row.child(
                        div()
                            .w(px(18.))
                            .flex_shrink_0()
                            .text_color(self.muted_text()),
                    );
                }
                let token = s.token.clone();
                let desk = cx.weak_entity();
                let origin = mark_edit::Heading::Window {
                    window: h,
                    host,
                    token: token.clone(),
                    revision: t.n.rev.clone(),
                };
                let line = heading.row;
                let title = heading.title.clone();
                list = list.child(
                    row.child(
                        div()
                            .id(("go-heading", i))
                            .when(writable, |element| {
                                let dest = outline::DragHeading {
                                    main: None,
                                    owner: s.id,
                                    revision: t.n.rev.clone(),
                                    title: title.clone(),
                                    row: line,
                                    level: heading.level,
                                    window: Some((h.window_id(), token.clone(), reader.is_some())),
                                };
                                let hover_target = dest.clone();
                                element
                                    .on_drag(dest.clone(), |item, _, w, cx| item.preview(w, cx))
                                    .drag_over::<outline::DragHeading>(move |d, source, _, _| {
                                        if source.row == line {
                                            d
                                        } else if !source.accepts_window(&hover_target) {
                                            d.text_color(rgb(0xe07080))
                                        } else if source.row < line {
                                            d.border_b_2().border_color(accent)
                                        } else {
                                            d.border_t_2().border_color(accent)
                                        }
                                    })
                                    .on_drop(cx.listener(
                                        move |d, source: &outline::DragHeading, w, cx| {
                                            d.drop_window_heading(source, &dest, w, cx);
                                        },
                                    ))
                            })
                            .flex_1()
                            .min_w_0()
                            .py_1()
                            .px_1()
                            .rounded_sm()
                            .when(cursor == Some(i), |d| {
                                d.bg(self.panel_active()).text_color(accent)
                            })
                            .truncate()
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover))
                            .child(title.clone())
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(format!(
                                    "{} · строка {}",
                                    title,
                                    line + 1
                                ))
                                .build(w, cx)
                            })
                            .on_click(cx.listener(move |d, e: &ClickEvent, _, cx| {
                                if let Some(t) = d.rail_source(h, &token, cx) {
                                    let at =
                                        t.e.read(cx).text().line_to_byte_idx(line, LineType::LF);
                                    d.rail_position(
                                        h,
                                        token.clone(),
                                        line as u32,
                                        at..at,
                                        other(e),
                                        cx,
                                    );
                                }
                            }))
                            .context_menu(move |menu, _, cx| origin.menu(menu, &desk, line, cx)),
                    ),
                );
            }
        } else {
            list = list
                .child(self.window_suggestions(h, host, r, t, &s.token, cx))
                .child(
                    div()
                        .mt_2()
                        .py_1()
                        .text_color(accent)
                        .child("ИСХОДЯЩИЕ ССЫЛКИ"),
                );
            for (i, link) in index.outgoing(&query).take(index.limit + 1) {
                count += 1;
                if count > index.limit {
                    break;
                }
                let open = index.expanded.filter(|(k, _)| *k == i);
                let toggle = s.token.clone();
                let token = s.token.clone();
                let label = link.label.clone();
                let target = link.target.clone();
                let tip = target.clone();
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id(("window-expand-link", i))
                                .role(Role::Button)
                                .aria_label(format!("Упоминания · {}", label))
                                .rounded_sm()
                                .hover(move |d| d.bg(hover))
                                .p_1()
                                .cursor_pointer()
                                .child(if open.is_some() { "▾" } else { "▸" })
                                .on_click(cx.listener(move |d, _, _, cx| {
                                    d.index_action(h, &toggle, cx, |x| {
                                        x.expanded = open.is_none().then_some((i, 0))
                                    })
                                })),
                        )
                        .child(
                            div()
                                .id(("window-follow", i))
                                .role(Role::Button)
                                .aria_label(format!("Перейти · {}", target))
                                .rounded_sm()
                                .px_1()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .py_1()
                                .cursor_pointer()
                                .hover(move |d| d.bg(hover))
                                .child(label)
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                                })
                                .on_click(cx.listener(move |d, e: &ClickEvent, _, cx| {
                                    d.rail_link(h, token.clone(), target.clone(), other(e), cx)
                                })),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(self.muted_text())
                                .child(link.count.to_string()),
                        ),
                );
                if let Some((_, offset)) = open {
                    let end = (offset + EXCERPTS).min(link.count);
                    for j in offset..end {
                        let Some(hit) = link.location(&index.text, j) else {
                            continue;
                        };
                        let token = s.token.clone();
                        let label = format!(
                            "{} · {}{}{}",
                            hit.row + 1,
                            hit.before,
                            hit.matched,
                            hit.after
                        );
                        list = list.child(
                            div()
                                .id(("window-occurrence", j))
                                .role(Role::Button)
                                .aria_label(label.clone())
                                .ml_3()
                                .py_1()
                                .rounded_sm()
                                .cursor_pointer()
                                .hover(move |d| d.bg(hover))
                                .child(label)
                                .on_click(cx.listener(move |d, e: &ClickEvent, _, cx| {
                                    let Some(r) = d.window_mentions.get(&h.window_id()) else {
                                        return;
                                    };
                                    if let Some(range) = hit.selection_in(&r.index.text) {
                                        d.rail_position(
                                            h,
                                            token.clone(),
                                            hit.row,
                                            range,
                                            other(e),
                                            cx,
                                        );
                                    }
                                })),
                        );
                    }
                    if link.count > EXCERPTS {
                        let mut pager = div().flex().gap_2().justify_center().child(format!(
                            "{}–{} из {}",
                            offset + 1,
                            end,
                            link.count
                        ));
                        for (label, to) in [
                            ("←", offset.checked_sub(EXCERPTS)),
                            ("→", (end < link.count).then_some(end)),
                        ] {
                            if let Some(to) = to {
                                let token = s.token.clone();
                                pager = pager.child(
                                    div()
                                        .id(("reference-page", to))
                                        .px_2()
                                        .cursor_pointer()
                                        .child(label)
                                        .hover(move |d| d.bg(hover))
                                        .on_click(cx.listener(move |d, _, _, cx| {
                                            d.index_action(h, &token, cx, |x| {
                                                x.expanded = Some((i, to))
                                            })
                                        })),
                                );
                            }
                        }
                        list = list.child(pager);
                    }
                }
            }
        }
        if count == 0 {
            list = list.child(if !query.is_empty() {
                "Нет совпадений"
            } else if r.kind == RightTab::Outline {
                "Нет заголовков"
            } else if r.kind == RightTab::Properties {
                "В этой заметке нет свойств"
            } else if r.kind == RightTab::Footnotes {
                "В этой заметке нет сносок"
            } else {
                "Нет ссылок"
            });
        } else if count > index.limit {
            let token = s.token.clone();
            list = list.child(
                div()
                    .id("more-window-references")
                    .py_2()
                    .cursor_pointer()
                    .text_color(accent)
                    .child("Показать ещё")
                    .on_click(cx.listener(move |d, _, _, cx| {
                        d.index_action(h, &token, cx, |x| x.limit += PAGE)
                    })),
            );
        }
        body.child(list)
    }
}
impl Popout {
    pub(super) fn reference_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let h = w.window_handle();
        if self
            .desk
            .read_with(cx, |d, cx| d.tag_filter_focused(Some(h.window_id()), w, cx))
            .unwrap_or(false)
        {
            let _ = self
                .desk
                .update(cx, |d, cx| d.tag_filter_key(Some(h.window_id()), e, w, cx));
            return true;
        }
        let Ok(true) = self.desk.read_with(cx, |d, cx| {
            d.window_mentions
                .get(&h.window_id())
                .is_some_and(|r| r.visible && !r.is_mentions() && r.index.focused(w, cx))
        }) else {
            return false;
        };
        let _ = self.desk.update(cx, |d, cx| {
            let Some(r) = d.window_mentions.get(&h.window_id()) else {
                return;
            };
            if r.index.input.read(cx).is_composing() {
                return;
            }
            match e.keystroke.key.as_str() {
                "escape" => d.focus_window_note(w, cx),
                "enter" if !e.is_held => {
                    let duplicate = e.keystroke.modifiers.control || e.keystroke.modifiers.platform;
                    d.sync_rail_index(w, cx);
                    let Some(r) = d.window_mentions.get_mut(&h.window_id()) else {
                        return;
                    };
                    if !r.index.focused(w, cx) {
                        return;
                    }
                    if r.index.pending.is_some() {
                        r.index.enter = Some(sidebar::Enter::new(&r.index.input, duplicate, w, cx));
                    } else {
                        d.open_first_reference(h, duplicate, cx);
                    }
                }
                _ => return,
            }
            w.prevent_default();
            cx.stop_propagation();
        });
        true
    }
}

impl Desk {
    fn open_first_reference(&self, h: AnyWindowHandle, duplicate: bool, cx: &mut Context<Self>) {
        let Some(r) = self.window_mentions.get(&h.window_id()) else {
            return;
        };
        if self.jump_busy(cx) {
            return;
        }
        let index = &r.index;
        let Some(s) = &index.source else {
            return;
        };
        let token = s.token.clone();
        if self.rail_source(h, &token, cx).is_none() {
            return;
        }
        let q = index.filter(cx);

        if r.kind == RightTab::Outline {
            if let Some(heading) = index.tree.first_on_page(&q) {
                let at = s.text.line_to_byte_idx(heading.row, LineType::LF);
                self.rail_position(h, token, heading.row as u32, at..at, duplicate, cx);
            }
        } else if r.kind == RightTab::Properties {
            if let Some(row) = index.first_property(&q) {
                self.property_position(h, s, row, duplicate, cx);
            }
        } else if r.kind == RightTab::Footnotes {
            if let Some(item) = index.notes.first(&q) {
                let n = &item.note;
                if duplicate {
                    self.rail_position(h, token, n.row, n.body.clone(), true, cx);
                } else {
                    self.note_position(h, token, n.row, n.body.clone(), true, cx);
                }
            }
        } else if let Some((_, link)) = index.outgoing(&q).next() {
            self.rail_link(h, token, link.target.clone(), duplicate, cx);
        }
    }
    pub(crate) fn window_heading_source(
        &self,
        h: AnyWindowHandle,
        token: &Arc<()>,
        revision: &str,
        cx: &App,
    ) -> Option<&Tab> {
        if !self.workspace.bookmarks_enabled
            || self.window_mentions.get(&h.window_id())?.kind != RightTab::Outline
        {
            return None;
        }
        let t = self.rail_source(h, token, cx)?;
        (t.n.rev == revision
            && t.conflict.is_none()
            && t.e.read(cx).committed_text() == t.n.text.as_str()
            && !self.v.changed(&t.n.path, revision))
        .then_some(t)
    }
    pub(crate) fn drop_window_heading(
        &mut self,
        source: &outline::DragHeading,
        dest: &outline::DragHeading,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let h = w.window_handle();
        let Some((window, token, reading)) = &source.window else {
            return false;
        };
        if *window != h.window_id() || source.row == dest.row {
            return false;
        }
        let result = (|| -> vault::Result<()> {
            if !source.accepts_window(dest)
                || !self
                    .rail_source(h, token, cx)
                    .is_some_and(|t| t.e.entity_id() == source.owner && t.in_window(h))
                || !self
                    .window_mentions
                    .get(window)
                    .is_some_and(|r| r.kind == RightTab::Outline && r.index.filter(cx).is_empty())
            {
                return Err(
                    "Перенос отменён · выберите заголовок того же уровня в исходной заметке".into(),
                );
            }
            let view = Root::read(w, cx)
                .view()
                .clone()
                .downcast::<Popout>()
                .map_err(|_| "Окно закрыто")?;
            let id = source.owner;
            view.read(cx)
                .section_ready(self, id, *reading, &source.revision, w, cx)?;
            let step = self.move_section_for(id, &source.revision, source.row, dest.row, w, cx)?;
            self.reveal_window_section(id, &step, w, cx);
            view.update(cx, |p, cx| {
                if let Some(reader) = p.readers.get_mut(&id) {
                    reader.history = Default::default();
                    reader.follow_selection();
                    reader.section = Some(step);
                }
                p.card_history = None;
                p.format_error = None;
                cx.notify();
            });
            Ok(())
        })();
        let moved = result.is_ok();
        if let Some(r) = self.window_mentions.get_mut(window) {
            r.error = result.err();
        }
        cx.notify();
        moved
    }

    fn reveal_window_section(
        &mut self,
        id: EntityId,
        step: &outline::Restore,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tabs.iter().find(|t| t.e.entity_id() == id) else {
            return;
        };
        let editor = t.e.clone();
        let text = editor.read(cx).text().clone();
        let row = step.destination;
        if let Some(r) = self.window_mentions.get_mut(&w.window_handle().window_id())
            && r.kind == RightTab::Outline
            && r.index.source.as_ref().is_some_and(|s| s.id == id)
            && r.index.pending.is_none()
        {
            r.index.reordered = Some((text.clone(), step.order));
        }
        let at = text.line_to_byte_idx(row, LineType::LF);
        editor.update(cx, |e, cx| {
            groups::reveal_selection(e, &(at..at), cx);
            e.set_cursor_position(gpui_component::input::Position::new(row as u32, 0), w, cx);
            e.focus(w, cx);
        });
    }
}
impl Popout {
    fn section_ready(
        &self,
        d: &Desk,
        id: EntityId,
        reading: bool,
        revision: &str,
        w: &Window,
        cx: &App,
    ) -> vault::Result<()> {
        let h = w.window_handle();
        if self.id != Some(id)
            || self.blank.active.is_some()
            || !d.has_window(h)
            || Target::current(d, h) != Some(Target::Editor(id))
            || self.palette.is_some()
            || self.field_sheet.is_some()
            || self.link_choice.is_some()
            || self.picture.is_some()
            || self.blank.quick.is_some()
            || self.search.input.read(cx).is_composing()
            || d.window_slides.contains_key(&h.window_id())
            || d.picker.is_some()
            || self.readers.contains_key(&id) != reading
        {
            return Err("Перенос отменён · активная вкладка или режим изменились".into());
        }
        if let Some(r) = self.readers.get(&id)
            && (r.revision != revision || r.loading || r.error.is_some() || r.after_task.is_some())
        {
            return Err("Дождитесь обновления страницы".into());
        }
        Ok(())
    }

    pub(super) fn replay_window_section(
        &mut self,
        id: EntityId,
        redo: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut step) = self.readers.get_mut(&id).and_then(|r| r.section.take()) else {
            return;
        };
        let result = self.desk.update(cx, |d, cx| -> vault::Result<()> {
            self.section_ready(d, id, true, &step.revision, w, cx)?;
            if step.redo != redo {
                return Err("Порядок действий изменился".into());
            }
            d.replay_section_for(id, &mut step, w, cx)?;
            d.reveal_window_section(id, &step, w, cx);
            Ok(())
        });
        if let Some(r) = self.readers.get_mut(&id) {
            if matches!(result, Ok(Ok(()))) {
                r.follow_selection();
            }
            r.section = Some(step);
        }
        self.format_error = match result {
            Ok(result) => result.err(),
            Err(_) => Some("Окно недоступно".into()),
        };
        cx.notify();
    }
}

impl Desk {
    pub(crate) fn validate_reference_window(
        &self,
        id: EntityId,
        pop: &Popout,
        w: &Window,
        cx: &App,
    ) -> Result<(), &'static str> {
        let h = w.window_handle();
        if pop.id != Some(id)
            || pop.blank.active.is_some()
            || pop.field_sheet.is_some()
            || pop.palette.is_some()
            || pop.link_choice.is_some()
            || pop.picture.is_some()
            || pop.blank.quick.is_some()
            || pop.search.input.read(cx).is_composing()
            || self.window_slides.contains_key(&h.window_id())
            || Target::current(self, h) != Some(Target::Editor(id))
            || self.mcp_dialog_open()
            || !self
                .link_source(id)
                .is_some_and(|t| t.in_window(h) && !t.opening && !t.e.read(cx).is_composing())
        {
            return Err("Focus the requested note and finish input first");
        }
        Ok(())
    }
    pub(crate) fn window_outline_panel(
        &self,
        id: EntityId,
        pop: &Popout,
        w: &Window,
        cx: &App,
    ) -> Result<outline::mcp::Panel, &'static str> {
        self.validate_reference_window(id, pop, w, cx)?;
        let h = w.window_handle();
        let rail = self
            .window_mentions
            .get(&h.window_id())
            .filter(|r| r.kind == RightTab::Outline)
            .ok_or("Open Outline in the requested window")?;
        let index = &rail.index;
        let s = index.source.as_ref().ok_or("Wait for headings")?;
        let t = self
            .rail_source(h, &s.token, cx)
            .ok_or("Wait for Outline to refresh")?;
        let active = s.id == id;
        let reader = pop.readers.get(&id);
        let row = if !active {
            None
        } else if let Some(r) = reader {
            outline::reading_heading_row(&r.scroll, &r.rows)
        } else {
            Some(t.e.read(cx).cursor_position().line as usize)
        };
        let saved = s.saved_outline && t.conflict.is_none();
        Ok(outline::mcp::Panel {
            owner: s.id,
            window: Some((h, reader.is_some())),
            source: s.token.clone(),
            input: index.input.clone(),
            scroll: index.scroll.clone(),
            filter: index.input.read(cx).value().to_string(),
            display_limit: index.limit,
            active,
            pinned: rail.pinned_to(s.id),
            saved,
            current: row.and_then(|row| index.tree.at_row(row)),
            dirty_hash: (!saved).then(|| crate::mcp_session::digest_hex(&s.text.to_string())),
        })
    }
    pub(crate) fn window_outline_tree(&self, h: AnyWindowHandle) -> Option<&outline::Tree> {
        Some(&self.window_mentions.get(&h.window_id())?.index.tree)
    }
    pub(crate) fn window_outline_parts(
        &mut self,
        h: AnyWindowHandle,
    ) -> Option<(&mut outline::Tree, &mut usize)> {
        let index = &mut self.window_mentions.get_mut(&h.window_id())?.index;
        Some((&mut index.tree, &mut index.limit))
    }
    pub(crate) fn window_outline_go(
        &self,
        h: AnyWindowHandle,
        token: Arc<()>,
        row: usize,
        duplicate: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let s = self
            .window_mentions
            .get(&h.window_id())
            .and_then(|r| r.index.source.as_ref())
            .ok_or("Outline closed")?;
        let at = s.text.line_to_byte_idx(row, LineType::LF);
        self.rail_position(h, token, row as u32, at..at, duplicate, cx);
        Ok(())
    }
    pub(crate) fn window_reference_pin(
        &mut self,
        h: AnyWindowHandle,
        pin: Option<EntityId>,
        cx: &mut Context<Self>,
    ) {
        if let Some(rail) = self.window_mentions.get_mut(&h.window_id()) {
            rail.set_pin(pin);
        }
        self.watch_backlinks(cx);
    }
}

impl Desk {
    pub(super) fn suggestion_source(&self, h: AnyWindowHandle, cx: &App) -> Option<Arc<()>> {
        let r = self.window_mentions.get(&h.window_id())?;
        let source = r.index.source.as_ref()?;
        let t = self.rail_source(h, &source.token, cx)?;
        (r.kind == RightTab::Outgoing && t.e.read(cx).value().as_ref() == t.n.text)
            .then(|| source.token.clone())
    }
    pub(crate) fn window_references(
        &mut self,
        session: &mut crate::mcp_session::references::Session,
        name: &str,
        a: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use crate::footnotes::rows::Action;
        use crate::mcp_session::references::{self as refs, Data, Effect, WAIT};
        let h = w.window_handle();
        if self.jump_busy(cx) || cx.has_active_drag() {
            return Err(WAIT);
        }
        let r = self.window_mentions.get(&h.window_id()).ok_or(WAIT)?;
        let index = &r.index;
        let source = index.source.as_ref().ok_or(WAIT)?;
        let token = source.token.clone();
        let t = self.rail_source(h, &token, cx).ok_or(WAIT)?;
        let indices;
        let data = match r.kind {
            RightTab::Footnotes => Data::Notes(&index.notes),
            RightTab::Outgoing => {
                indices = index
                    .outgoing(&index.filter(cx))
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>();
                Data::Links(&index.text, &index.links, &indices)
            }
            _ => return Err("Open footnotes or outgoing in the requested window"),
        };
        let panel = refs::Panel {
            active: self.window_tab(h).map(|t| t.e.entity_id()),
            path: &t.n.path,
            source: &token,
            input: &index.input,
            scroll: &index.scroll,
            pinned: r.pinned_to(source.id),
            start: 0,
            limit: index.limit,
            paged: false,
            expanded: index.expanded,
            data,
        };
        match session.dispatch(panel, name, a, w, cx)? {
            Effect::Done(reply) => return Ok(reply),
            Effect::Pin(on) => self.window_reference_pin(h, on.then_some(source.id), cx),
            Effect::More => self.index_action(h, &token, cx, |x| x.limit += PAGE),
            Effect::Details(i, start) => {
                self.index_action(h, &token, cx, |x| x.expanded = start.map(|j| (i, j)))
            }
            Effect::Note(Action::Page(i, to)) => {
                self.index_action(h, &token, cx, |x| x.expanded = Some((i, to)))
            }
            Effect::Note(Action::Jump(row, range, edit)) => {
                self.note_position(h, token, row, range, edit, cx)
            }
            Effect::Note(Action::Duplicate(row, range)) => {
                self.rail_position(h, token, row, range, true, cx)
            }
            Effect::Link(target, beside) => self.rail_link(h, token, target, beside, cx),
            Effect::Hit(hit, duplicate) => {
                let range = hit.selection_in(&index.text).ok_or(WAIT)?;
                self.rail_position(h, token, hit.row, range, duplicate, cx)
            }
            Effect::Page(_) => return Err(WAIT),
        }
        cx.notify();
        Ok(refs::dispatched())
    }
}
