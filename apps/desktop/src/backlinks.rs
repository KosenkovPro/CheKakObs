use super::*;
use std::sync::Weak;
use vault::{
    SearchOrder,
    mentions::{Options, Report},
};

const PAGE: usize = 20;
#[derive(Clone)]
pub(super) enum Op {
    Refresh,
    Sort,
    Order(SearchOrder),
    Context,
    Collapse,
    Filter,
    Section(usize),
    Page(usize, usize),
    Link(usize, usize, Arc<()>),
}
pub(super) struct Panel {
    pub result: Option<vault::Result<Report>>,
    pub filter: Entity<InputState>,
    show_filter: bool,
    query: String,
    excluded: String,
    target: String,
    target_rev: String,
    source: Weak<Vault>,
    generation: Arc<()>,
    pub stamp: Arc<()>,
    task: Option<Task<()>>,
    order: SearchOrder,
    menu: bool,
    expanded: bool,
    collapsed: bool,
    folded: [bool; 2],
    page: [usize; 2],
}
impl Panel {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Desk>) -> Self {
        Self {
            result: None,
            filter: cx.new(|cx| InputState::new(w, cx).placeholder("Фильтр по запросу")),
            query: String::new(),
            excluded: String::new(),
            show_filter: false,
            target: String::new(),
            target_rev: String::new(),
            source: Weak::new(),
            generation: Arc::new(()),
            stamp: Arc::new(()),
            task: None,
            order: SearchOrder::Name,
            menu: false,
            expanded: false,
            collapsed: false,
            folded: [false; 2],
            page: [0; 2],
        }
    }
    pub(super) fn running(&self) -> bool {
        self.task.is_some()
    }
    pub(super) fn reset(&mut self) {
        self.stamp = Arc::new(());
        self.task = None;
        self.generation = Arc::new(());
        self.result = None;
        self.page = [0; 2];
    }
}
impl Desk {
    pub(super) fn toggle_backlinks(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.leave_graph();
        self.history = None;
        self.drafts = None;
        self.trash = None;
        if self.right && self.backlinks.is_some() {
            self.backlinks = None;
            self.focus_document(w, cx);
            return;
        }
        self.right = true;
        self.backlinks = Some(Panel::new(w, cx));
    }
    pub(super) fn sync_document_links(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let visible: Vec<_> = self
            .live_views()
            .filter_map(|v| {
                self.tabs
                    .iter()
                    .find(|t| t.show_footer && t.n.path == v.path)
                    .map(|t| t.e.entity_id())
            })
            .collect();
        for t in &mut self.tabs {
            if !self.workspace.backlinks || !t.show_footer {
                t.footer = None;
            } else if visible.contains(&t.e.entity_id()) {
                t.footer.get_or_insert_with(|| Panel::new(w, cx));
            } else if let Some(p) = &mut t.footer
                && p.task.is_some()
            {
                p.reset()
            }
        }
    }
    fn mention_tab(&self, owner: Option<EntityId>) -> Option<&Tab> {
        match owner {
            Some(id) => {
                let note = self
                    .linked_backlinks
                    .iter()
                    .find(|l| l.id() == id)
                    .map_or(id, |l| l.note);
                self.tabs.iter().find(|t| t.e.entity_id() == note)
            }
            None => self.link_tab(),
        }
    }
    fn mentions_mut(&mut self, owner: Option<EntityId>) -> Option<&mut Panel> {
        if let Some(id) = owner
            && let Some(l) = self.linked_backlinks.iter_mut().find(|l| l.id() == id)
        {
            return Some(&mut l.panel);
        }
        match owner {
            Some(id) => self
                .tabs
                .iter_mut()
                .find(|t| t.e.entity_id() == id)?
                .footer
                .as_mut(),
            None => self.backlinks.as_mut(),
        }
    }
    pub(super) fn watch_backlinks(&mut self, cx: &mut Context<Self>) {
        if self.backlinks.is_some() {
            self.watch_panel(None, cx)
        }
        self.sync_linked();
        if self.workspace.backlinks {
            if let Some(l) = self.linked_backlinks.last() {
                self.watch_panel(Some(l.id()), cx)
            }
            let ids: Vec<_> = self
                .live_views()
                .filter_map(|v| self.document_owner(v.path))
                .collect();
            for id in ids {
                self.watch_panel(Some(id), cx)
            }
        }
    }
    pub(super) fn document_owner(&self, path: &str) -> Option<EntityId> {
        self.tabs
            .iter()
            .find(|t| t.n.path == path && t.footer.is_some())
            .map(|t| t.e.entity_id())
    }
    fn watch_panel(&mut self, owner: Option<EntityId>, cx: &mut Context<Self>) {
        let enabled = owner.is_some()
            || self.right && self.graph.is_none() && self.tags.is_none() && self.history.is_none();
        let Some((target, target_rev)) = self
            .mention_tab(owner)
            .filter(|_| enabled)
            .map(|t| (t.n.path.clone(), t.n.rev.clone()))
        else {
            if let Some(p) = self.mentions_mut(owner)
                && p.task.is_some()
            {
                p.reset()
            }
            return;
        };
        let v = self.v.clone();
        let excluded = self.workspace.search.excluded.clone();
        let Some(p) = self.mentions_mut(owner) else {
            return;
        };
        let query = if p.show_filter {
            p.filter.read(cx).value().to_string()
        } else {
            String::new()
        };
        if p.target != target
            || p.target_rev != target_rev
            || !p.source.ptr_eq(&Arc::downgrade(&v))
            || p.query != query
            || p.excluded != excluded
        {
            p.reset();
            p.target = target;
            p.target_rev = target_rev.clone();
            p.source = Arc::downgrade(&v);
            p.query = query;
            p.excluded = excluded.clone();
            cx.notify();
        }
        if p.task.is_some() || p.filter.read(cx).is_composing() {
            return;
        }
        let generation = Arc::downgrade(&p.generation);
        let target = p.target.clone();

        let options = Arc::new(Options {
            order: p.order,
            filter: p.query.clone(),
            expanded: p.expanded,
            excluded: p.excluded.clone(),
        });
        p.task = Some(cx.spawn(async move |this, cx| {
            let mut watch: Option<vault::QueryWatch> = None;
            loop {
                let (vault, path, opts, token) = (
                    v.clone(),
                    target.clone(),
                    options.clone(),
                    generation.clone(),
                );
                let (next, result) = cx
                    .background_executor()
                    .spawn(async move {
                        let cancel = || token.strong_count() == 0;
                        if let Some(old) = watch
                            && !old.changed(&vault, cancel)
                        {
                            return (Some(old), None);
                        }
                        let next = vault::QueryWatch::capture(&vault, cancel);
                        if next.is_none() {
                            return (None, None);
                        }
                        (next, Some(vault.mentions(&path, &opts, cancel)))
                    })
                    .await;
                if next.is_none() {
                    return;
                }
                watch = next;
                if let Some(result) = result
                    && this
                        .update(cx, |s, cx| {
                            if !s
                                .mention_tab(owner)
                                .is_some_and(|t| t.n.path == target && t.n.rev == target_rev)
                            {
                                return false;
                            }
                            let valid = Arc::ptr_eq(&v, &s.v);
                            let Some(p) = s.mentions_mut(owner) else {
                                return false;
                            };
                            if !generation.ptr_eq(&Arc::downgrade(&p.generation)) || !valid {
                                return false;
                            }
                            if let Ok(r) = &result {
                                for (i, len) in
                                    [r.linked.len(), r.plain.len()].into_iter().enumerate()
                                {
                                    if p.page[i] >= len {
                                        p.page[i] = 0
                                    }
                                }
                            }
                            p.stamp = Arc::new(());
                            p.result = Some(result);
                            cx.notify();
                            true
                        })
                        .ok()
                        != Some(true)
                {
                    return;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(4))
                    .await;
            }
        }));
    }
    fn convert_mention(
        &mut self,
        owner: Option<EntityId>,
        i: usize,
        j: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let p = match owner {
            Some(id) => self
                .linked_backlinks
                .iter()
                .find(|l| l.id() == id)
                .map(|l| &l.panel)
                .or_else(|| self.mention_tab(owner).and_then(|t| t.footer.as_ref())),
            None => self.backlinks.as_ref(),
        }
        .ok_or("Обновите упоминания")?;
        let source = p
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|r| r.plain.get(i))
            .ok_or("Обновите упоминания")?;
        let hit = source.hits.get(j).ok_or("Обновите упоминания")?;
        if !p.source.ptr_eq(&Arc::downgrade(&self.v))
            || !self
                .mention_tab(owner)
                .is_some_and(|t| t.n.path == p.target)
            || self.tabs.iter().any(|t| {
                (t.n.path == source.path || t.n.path == p.target)
                    && (t.e.read(cx).is_composing()
                        || t.e.read(cx).value().as_ref() != t.n.text
                        || t.conflict.is_some())
            })
        {
            return Err("Сохраните изменения и обновите упоминания".into());
        }
        let next = self.v.link_mention_with(hit, self.workspace.links)?;
        if let Some(t) = self.tabs.iter_mut().find(|t| t.n.path == next.path) {
            t.e.update(cx, |e, cx| reload::replace(e, &t.n.text, &next.text, w, cx));
            t.n = next;
            if let Some(tags) = &mut self.tags {
                tags.update_note(&t.n)
            }
        }
        self.reload_page(cx);
        self.build_graph(true, cx);
        if !self.term.is_empty() {
            self.refresh(cx)
        }
        Ok(())
    }
    pub(super) fn mention_op(
        &mut self,
        owner: Option<EntityId>,
        op: Op,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use Op::*;
        let Some(p) = self.mentions_mut(owner) else {
            return;
        };
        match op {
            Refresh => p.reset(),
            Sort => p.menu = !p.menu,
            Order(order) => {
                p.order = order;
                p.menu = false;
                p.reset()
            }
            Context => {
                p.expanded = !p.expanded;
                p.reset()
            }
            Collapse => p.collapsed = !p.collapsed,
            Filter => {
                p.show_filter = !p.show_filter;
                if p.show_filter {
                    p.filter.update(cx, |q, cx| q.focus(w, cx))
                } else {
                    self.focus_document(w, cx)
                }
            }
            Section(i) => p.folded[i] = !p.folded[i],
            Page(i, start) => p.page[i] = start,
            Link(i, j, stamp) => {
                if !Arc::ptr_eq(&stamp, &p.stamp) {
                    self.status = "Список изменился · выберите упоминание ещё раз".into();
                    return;
                }
                self.status = self
                    .convert_mention(owner, i, j, w, cx)
                    .map_or_else(|e| e, |()| "Упоминание связано".into());
                if let Some(p) = self.mentions_mut(owner) {
                    p.reset()
                }
            }
        }
        cx.notify()
    }
    pub(super) fn mentions_view(
        &self,
        owner: Option<EntityId>,
        p: &Panel,
        cx: &Context<Self>,
    ) -> Div {
        use Op::*;
        #[cfg(all(test, windows))]
        let marker = if self
            .linked_backlinks
            .last()
            .is_some_and(|l| Some(l.id()) == owner)
        {
            189602
        } else {
            189600
        };
        let button = |id, label, op| {
            self.btn(
                id,
                label,
                match owner {
                    Some(id) => Cmd::DocumentMention(id, op),
                    None => Cmd::Mention(op),
                },
                cx,
            )
        };
        let mut view = div()
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .child(button(
                        95000,
                        if p.collapsed {
                            "Развернуть"
                        } else {
                            "Свернуть"
                        }
                        .into(),
                        Collapse,
                    ))
                    .child(button(
                        95001,
                        if p.expanded {
                            "✓ Контекст"
                        } else {
                            "Контекст"
                        }
                        .into(),
                        Context,
                    ))
                    .child(button(95002, "Фильтр".into(), Filter))
                    .child(button(95003, "↻".into(), Refresh)),
            )
            .child(button(95004, format!("↕ {}", p.order.label()), Sort));
        if p.menu {
            for (i, order) in SearchOrder::ALL.into_iter().enumerate() {
                view = view.child(button(95010 + i, order.label().into(), Order(order)))
            }
        }
        if p.show_filter {
            view = view.child(Input::new(&p.filter))
        }
        let report = match &p.result {
            None => return view.child("Поиск упоминаний…"),
            Some(Err(e)) => return view.child(e.clone()),
            Some(Ok(report)) => report,
        };
        if report.skipped > 0 {
            view = view.child(format!("Пропущено файлов · {}", report.skipped))
        }
        for (section, (name, groups)) in [("Ссылки", &report.linked), ("Без ссылки", &report.plain)]
            .into_iter()
            .enumerate()
        {
            let count = groups.iter().map(|g| g.count).sum::<usize>();
            if owner.is_none() && (section == 1) != self.sidebar.plain {
                continue;
            }
            let arrow = if p.folded[section] { "▸" } else { "▾" };
            view = view.child(div().text_color(self.accent()).child(button(
                95020 + section,
                format!("{arrow} {name} · {count}"),
                Section(section),
            )));
            if p.folded[section] {
                continue;
            }
            let start = p.page[section];
            let base = 96000 + section * 2000;
            if start > 0 {
                view = view.child(button(
                    95030 + section,
                    "← Назад".into(),
                    Page(section, start - PAGE),
                ))
            }
            for (i, g) in groups.iter().enumerate().skip(start).take(PAGE) {
                let id = base + (i - start) * 70;
                view = view.child(self.btn(
                    id,
                    format!("{} · {}", g.path, g.count),
                    Cmd::Open(g.path.clone()),
                    cx,
                ));
                if p.collapsed {
                    continue;
                }
                for (j, h) in g.hits.iter().enumerate() {
                    let hover = self.selected();
                    let range = h.before.len()..h.before.len() + h.text.len();
                    let label = StyledText::new(format!("{}{}{}", h.before, h.text, h.after))
                        .with_highlights([(
                            range,
                            HighlightStyle {
                                background_color: Some(hover.into()),
                                color: Some(self.accent().into()),
                                ..Default::default()
                            },
                        )]);
                    let path = g.path.clone();
                    let hit = h.navigation();
                    let stamp = p.stamp.clone();
                    view = view.child(
                        div()
                            .id(("mention", id + j))
                            .when(owner.is_some() && i == 0 && j == 0, |d| {
                                #[cfg(all(test, windows))]
                                let d = smoke::toolbar_point(d, marker + section);
                                d
                            })
                            .cursor_pointer()
                            .rounded_sm()
                            .px_2()
                            .py_1()
                            .hover(move |d| d.bg(hover))
                            .child(label)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                if s.mentions_mut(owner)
                                    .is_some_and(|panel| Arc::ptr_eq(&stamp, &panel.stamp))
                                {
                                    s.open_checked_hit(path.clone(), hit.clone(), true, w, cx);
                                }
                            })),
                    );
                    if h.can_link()
                        && self
                            .mention_tab(owner)
                            .is_some_and(|t| t.n.path == p.target)
                    {
                        view = view.child(div().text_color(self.accent()).child(button(
                            id + j + 1,
                            "Связать".into(),
                            Link(i, j, p.stamp.clone()),
                        )))
                    }
                }
                if g.hits.len() < g.count && !g.path.ends_with(".canvas") {
                    view = view.child(format!("Показано {} из {}", g.hits.len(), g.count))
                }
            }
            if groups.len() > start + PAGE {
                view = view.child(button(
                    95040 + section,
                    "Далее →".into(),
                    Page(section, start + PAGE),
                ))
            }
        }
        view
    }
}

pub(super) const FOOTER_HEIGHT: f32 = 276.;
impl Desk {
    pub(super) fn document_panel(&self, owner: EntityId, cx: &Context<Self>) -> Option<AnyElement> {
        let tab = self.mention_tab(Some(owner))?;
        let panel = tab.footer.as_ref()?;
        if !self.workspace.backlinks
            || !tab.show_footer
            || tab.n.path != panel.target
            || tab.n.rev != panel.target_rev
        {
            return None;
        }
        Some(
            div()
                .id("document-backlinks")
                .w_full()
                .h(px(FOOTER_HEIGHT))
                .flex_none()
                .border_t_1()
                .border_color(self.selected())
                .pt_2()
                .px_2()
                .overflow_y_scroll()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_sm()
                        .text_color(self.accent())
                        .mb_1()
                        .child("Обратные ссылки"),
                )
                .child(self.mentions_view(Some(owner), panel, cx))
                .into_any_element(),
        )
    }
}
