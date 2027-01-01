use super::*;
use gpui_component::input::Rope;
use mentions::Rail;
use palette::Target;
use ropey::{LineType, extra::esoterica::ropes_are_instances};

pub(crate) const PAGE: usize = 100;
use crate::sidebar::link_cursor::{self, EXCERPTS};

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
    Outline(Vec<vault::Heading>, [u8; 32]),
    Links(String, Vec<vault::Outgoing>),
}
pub(super) struct Index {
    pub(super) list_stamp: Arc<()>,
    pub(super) input: Entity<InputState>,
    fields: Option<std::rc::Rc<fields::Snapshot>>,
    notes: crate::footnotes::rows::Entries,
    source: Option<Source>,
    tree: outline::Tree,
    parked: Option<vault::WindowOutline>,
    links: Vec<vault::Outgoing>,
    link_cursor: link_cursor::Cursor,
    link_start: usize,
    pub(super) links_folded: bool,
    pub(super) parked_links: Option<vault::OutgoingPosition>,
    pub(super) parked_suggestions: Option<vault::SuggestionPosition>,
    filtered_count: std::cell::RefCell<Option<(String, usize)>>,
    text: String,
    enter: Option<sidebar::Enter<Modifiers>>,
    pending: Option<Task<()>>,
    subscription: Option<Subscription>,
    limit: usize,
    expanded: Option<(usize, usize)>,
    pub(super) scroll: ScrollHandle,
}
const REFERENCE_TABS: [RightTab; 4] = [
    RightTab::Outline,
    RightTab::Outgoing,
    RightTab::Footnotes,
    RightTab::Properties,
];

pub(super) struct Indices([Index; 4]);

impl Desk {
    pub(crate) fn translate_window_filters(
        &self,
        lang: vault::UiLanguage,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for rail in self.window_mentions.values() {
            for (index, label) in rail.index.0.iter().zip(Indices::labels(lang)) {
                index
                    .input
                    .update(cx, |q, cx| q.set_placeholder(label, w, cx));
            }
        }
    }
}

impl Indices {
    fn labels(lang: vault::UiLanguage) -> [&'static str; 4] {
        [
            lang.text("Найти заголовок", "Find heading"),
            lang.text("Найти ссылку", "Find link"),
            lang.text("Найти сноску", "Find footnote"),
            lang.text("Найти свойство или значение", "Find property or value"),
        ]
    }

    pub(super) fn new(
        w: &mut Window,
        cx: &mut Context<Desk>,
        filters: [String; 4],
        mut parked: Option<vault::WindowOutline>,
        lang: vault::UiLanguage,
    ) -> Self {
        let labels = Self::labels(lang);
        let mut filters = filters;
        Self(std::array::from_fn(|i| {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(labels[i])
                    .default_value(std::mem::take(&mut filters[i]))
            });
            cx.subscribe(
                &input,
                |d, q, ev: &gpui_component::input::InputEvent, cx| {
                    if matches!(ev, gpui_component::input::InputEvent::Change)
                        && let Some((rail, kind)) = d.window_mentions.values_mut().find_map(|r| {
                            let kind = REFERENCE_TABS
                                .into_iter()
                                .find(|&kind| r.index[kind].input == q)?;
                            Some((r, kind))
                        })
                    {
                        if kind == RightTab::Outgoing
                            && let Some(panel) = rail.suggestions.as_mut()
                        {
                            panel.filter_edited();
                        }
                        rail.index[kind].reset_list();
                        cx.notify();
                    }
                },
            )
            .detach();
            Index::new(
                input,
                if REFERENCE_TABS[i] == RightTab::Outline {
                    parked.take()
                } else {
                    None
                },
            )
        }))
    }
    pub(super) fn filters(&self, cx: &App) -> [String; 4] {
        self.0
            .each_ref()
            .map(|index| index.input.read(cx).value().to_string())
    }
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.0.iter().any(|x| x.input.read(cx).is_composing())
    }
    fn matching(&self, token: &Arc<()>) -> Option<RightTab> {
        REFERENCE_TABS.into_iter().find(|&kind| {
            self[kind]
                .source
                .as_ref()
                .is_some_and(|s| Arc::ptr_eq(&s.token, token))
        })
    }
}
impl std::ops::Index<RightTab> for Indices {
    type Output = Index;
    fn index(&self, kind: RightTab) -> &Index {
        &self.0[REFERENCE_TABS
            .iter()
            .position(|k| *k == kind)
            .expect("reference tab")]
    }
}
impl std::ops::IndexMut<RightTab> for Indices {
    fn index_mut(&mut self, kind: RightTab) -> &mut Index {
        &mut self.0[REFERENCE_TABS
            .iter()
            .position(|k| *k == kind)
            .expect("reference tab")]
    }
}
impl Rail {
    pub(super) fn focused_reference(&self, w: &Window, cx: &App) -> Option<RightTab> {
        REFERENCE_TABS
            .into_iter()
            .find(|&kind| self.shows(kind) && self.index[kind].focused(w, cx))
    }
}
impl Index {
    fn new(input: Entity<InputState>, parked: Option<vault::WindowOutline>) -> Self {
        Self {
            list_stamp: Arc::new(()),
            fields: None,
            input,
            notes: Default::default(),
            source: None,
            tree: Default::default(),
            parked,
            links: vec![],
            link_cursor: Default::default(),
            link_start: 0,
            links_folded: false,
            parked_links: None,
            parked_suggestions: None,
            filtered_count: Default::default(),
            text: String::new(),
            enter: None,
            pending: None,
            subscription: None,
            limit: PAGE,
            expanded: None,
            scroll: ScrollHandle::new(),
        }
    }
    fn active_outline(&self, desk: Option<&Desk>) -> Option<vault::WindowOutline> {
        let s = self.source.as_ref()?;
        if self.pending.is_some() || s.kind != RightTab::Outline {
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
    fn apply_step(&mut self, step: link_cursor::Step) {
        if self.link_start != step.start {
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        self.link_start = step.start;
        self.expanded = step.expanded;
        self.link_cursor.select(step.selected);
    }

    pub(super) fn snapshot_links(&self, desk: &Desk, cx: &App) -> Option<vault::OutgoingPosition> {
        if self.source.is_none() || self.pending.is_some() {
            return self.parked_links.clone();
        }
        let s = self.source.as_ref()?;
        let t = desk.link_source(s.id)?;
        if s.kind != RightTab::Outgoing || s.path != t.n.path || self.text != t.n.text {
            return None;
        }
        link_cursor::snapshot(
            &s.path,
            &t.n.rev,
            &self.filter(cx),
            self.link_start,
            self.limit,
            self.expanded,
            &self.link_cursor,
            &self.scroll,
        )
    }

    fn fold_links(&mut self, folded: bool) {
        if self.links_folded != folded
            && self.pending.is_none()
            && let Some(s) = &mut self.source
            && s.kind == RightTab::Outgoing
        {
            // Invalidate clicks and deferred Enter from the previous rendering.
            s.token = Arc::new(());
            self.enter = None;
            self.links_folded = folded;
            self.link_cursor.fold(folded, &self.scroll);
        }
    }

    fn outgoing_count(&self, query: &str) -> usize {
        if query.is_empty() {
            return self.links.len();
        }
        let mut cached = self.filtered_count.borrow_mut();
        if let Some((filter, count)) = cached.as_ref()
            && filter == query
        {
            return *count;
        }
        let count = self.outgoing(query).count();
        *cached = Some((query.to_owned(), count));
        count
    }

    fn reset_list(&mut self) {
        // Parsing can finish after a filter change. Keep the parser token
        // intact, but revoke actions bound to the previous list.
        self.list_stamp = Arc::new(());
        self.filtered_count.get_mut().take();
        self.enter = None;
        self.link_cursor.select(None);
        self.link_start = 0;
        self.tree.reset_navigation();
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
        let filter = vault::OutgoingFilter::new(query);
        self.links
            .iter()
            .enumerate()
            .filter(move |(_, l)| filter.matches_in(l, &self.text))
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
                || !rail.shows(RightTab::Outgoing)
                || !rail
                    .source(self, RightTab::Outgoing)
                    .is_some_and(|t| p.valid_buffer(self, t, cx)))
        {
            let refreshed = rail
                .source(self, RightTab::Outgoing)
                .filter(|_| rail.visible && rail.shows(RightTab::Outgoing))
                .and_then(|t| self.refresh_saved_suggestions(p, t, Some(key), cx));
            let rail = self.window_mentions.get_mut(&key).unwrap();
            rail.park_suggestions();
            rail.suggestions = refreshed;
        }
        for kind in REFERENCE_TABS {
            self.sync_reference_tab(w, kind, cx);
        }
        let rail = &self.window_mentions[&key];
        let index = &rail.index[RightTab::Outgoing];
        if rail.shows(RightTab::Outgoing)
            && !index.input.read(cx).is_composing()
            && rail.suggestions.is_none()
            && let Some(saved) = &index.parked_suggestions
            && let Some(t) = rail.source(self, RightTab::Outgoing)
            && !t.opening
            && !t.e.read(cx).is_composing()
            && index.pending.is_none()
            && index
                .source
                .as_ref()
                .is_some_and(|s| s.matches(t, RightTab::Outgoing, cx))
            && let Some(panel) = self.restore_suggestions(t, Some(key), saved, cx)
        {
            let rail = self.window_mentions.get_mut(&key).unwrap();
            rail.index[RightTab::Outgoing].parked_suggestions = None;
            rail.suggestions = Some(panel);
        }
    }

    fn sync_reference_tab(&mut self, w: &Window, kind: RightTab, cx: &mut Context<Self>) {
        let h = w.window_handle();
        let key = h.window_id();
        let rail = &self.window_mentions[&key];
        let Some(t) = rail
            .source(self, kind)
            .filter(|_| rail.shows(kind) && !(kind == RightTab::Properties && rail.catalog.active))
        else {
            if rail.index[kind].source.is_some() {
                let parked = if kind == RightTab::Outgoing {
                    rail.index[kind].snapshot_links(self, cx)
                } else {
                    None
                };
                let index = &mut self.window_mentions.get_mut(&key).unwrap().index[kind];
                index.parked_links = parked;
                index.clear();
            }
            return;
        };
        if rail.index[kind]
            .source
            .as_ref()
            .is_some_and(|s| s.matches(t, kind, cx))
        {
            let index = &rail.index[kind];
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
                self.window_mentions.get_mut(&key).unwrap().index[kind].limit += PAGE;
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
        let index = &mut r.index[kind];
        if !index.source.as_ref().is_some_and(|s| s.id == source.id) {
            index.clear();
            index.subscription = Some(cx.observe(&editor, |_, _, cx| cx.notify()));
        }
        index.enter = None;
        if matches!(
            kind,
            RightTab::Outgoing | RightTab::Footnotes | RightTab::Properties
        ) {
            index.reset_list();
        }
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
                        Parsed::Outline(vault::outline(&text), vault::outline_digest(&text))
                    } else if kind == RightTab::Footnotes {
                        Parsed::Footnotes(crate::footnotes::rows::parse(&text))
                    } else {
                        let links = vault::outgoing(&text);
                        Parsed::Links(text, links)
                    }
                })
                .await;
            let _ = this.update(cx, |d, cx| {
                let saved_revision = if let Parsed::Links(text, _) = &parsed {
                    d.window_mentions
                        .get(&key)
                        .and_then(|r| r.index[kind].source.as_ref())
                        .filter(|s| token.ptr_eq(&Arc::downgrade(&s.token)))
                        .and_then(|s| {
                            d.link_source(s.id)
                                .filter(|t| t.n.path == s.path && t.n.text == *text)
                        })
                        .map(|t| t.n.rev.clone())
                } else {
                    None
                };
                let Some(r) = d.window_mentions.get_mut(&key) else {
                    return;
                };
                let index = &mut r.index[kind];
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
                    Parsed::Outline(rows, digest) => {
                        index.tree.install_buffer(rows, digest);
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
                    Parsed::Links(text, links) => {
                        index.filtered_count.get_mut().take();
                        index.links = links;
                        index.text = text;
                        if let Some(saved) = index.parked_links.take()
                            && let Some(revision) = saved_revision
                        {
                            let query = index.filter(cx);
                            let step = link_cursor::restore(
                                &saved,
                                &s.path,
                                &revision,
                                &query,
                                &index.links,
                                index.outgoing(&query).map(|(i, _)| i),
                                false,
                            );
                            if let Some(step) = step {
                                index.limit = saved.limit;
                                index.link_start = step.start;
                                index.expanded = step.expanded;
                                index
                                    .link_cursor
                                    .resume(&saved, index.links_folded, &index.scroll);
                            }
                        }
                    }
                }
                if let Some(done) = index.pending.take() {
                    done.detach();
                }
                if let Some(enter) = index.enter.take() {
                    enter.dispatch(cx, move |d, input, modifiers, _, cx| {
                        if d.window_mentions.get(&key).is_some_and(|r| {
                            r.index[kind].input == *input
                                && r.index[kind]
                                    .source
                                    .as_ref()
                                    .is_some_and(|s| token.ptr_eq(&Arc::downgrade(&s.token)))
                        }) {
                            d.open_first_reference(h, kind, modifiers, false, cx);
                        }
                    });
                }
                cx.notify();
            });
        }));
    }

    fn outline_target(&self, h: AnyWindowHandle, owner: EntityId, cx: &App) -> Option<EntityId> {
        let target = Target::current(self, h)?;
        let source = match target {
            Target::Editor(id) => id,
            Target::Blank(k) => self.linked_tab(h, k)?.source,
        };
        if source != owner {
            return None;
        }
        Some(target.navigation_editor(self, h, cx)?.entity_id())
    }

    pub(crate) fn rail_source(
        &self,
        h: AnyWindowHandle,
        token: &Arc<()>,
        cx: &App,
    ) -> Option<&Tab> {
        let r = self.window_mentions.get(&h.window_id())?;
        let kind = r.index.matching(token)?;
        let index = &r.index[kind];
        let source = index.source.as_ref()?;
        let t = r.source(self, kind)?;
        (r.visible
            && self.rail_enabled(kind)
            && r.shows(kind)
            && index.pending.is_none()
            && Arc::ptr_eq(token, &source.token)
            && source.matches(t, kind, cx)
            && !t.e.read(cx).is_composing()
            && !r.index.composing(cx)
            && !r.report_composing(cx)
            && !self.tag_filter_composing(Some(h.window_id()), cx))
        .then_some(t)
    }
    fn rail_occurrence(
        &self,
        h: AnyWindowHandle,
        token: Arc<()>,
        row: u32,
        range: std::ops::Range<usize>,
        opening: crate::search_panel::SearchOpen,
        cx: &mut Context<Self>,
    ) {
        use crate::search_panel::SearchOpen;
        let SearchOpen::Place(place) = opening else {
            return self.rail_position(h, token, row, range, opening == SearchOpen::Duplicate, cx);
        };
        self.rail_place_source(h, token, range, place, None, cx);
    }

    pub(super) fn rail_place_source(
        &self,
        h: AnyWindowHandle,
        token: Arc<()>,
        range: std::ops::Range<usize>,
        place: crate::search_panel::SearchPlace,
        suggestion: Option<Arc<()>>,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = Target::current(self, h) else {
            return;
        };
        let visit = match target {
            Target::Blank(k) => self.linked_tab(h, k).map(|l| l.visit_id),
            _ => None,
        };
        let Some(rail) = self.window_mentions.get(&h.window_id()) else {
            return;
        };
        let Some(kind) = rail.index.matching(&token) else {
            return;
        };
        let index = &rail.index[kind];
        let stamp = index.list_stamp.clone();
        let filter = index.input.read(cx).value();
        let page = (index.link_start, index.limit, index.expanded);
        let main = self.settings_owner;
        let group = Arc::downgrade(&self.main_links[0].group);
        let desk = cx.weak_entity();
        // Leave the secondary window update before changing the main layout.
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, w, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if Target::current(d, h) != Some(target)
                        || !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group))
                        || matches!(target, Target::Blank(k) if d.linked_tab(h, k).map(|l| l.visit_id) != visit)
                    {
                        return;
                    }
                    let Some(rail) = d.window_mentions.get(&h.window_id()) else { return };
                    let index = &rail.index[kind];
                    if !Arc::ptr_eq(&stamp, &index.list_stamp)
                        || (kind == RightTab::Outgoing && suggestion.is_none() && index.links_folded)
                        || (kind == RightTab::Properties && rail.catalog.active)
                        || index.input.read(cx).value() != filter
                        || (index.link_start, index.limit, index.expanded) != page
                    {
                        return;
                    }
                    let Some(t) = d.rail_source(h, &token, cx) else { return };
                    if let Some(expected) = &suggestion
                        && !rail.suggestions.as_ref().is_some_and(|p| {
                            !p.folded() && Arc::ptr_eq(expected, &p.stamp()) && p.valid_buffer(d, t, cx)
                        })
                    {
                        return;
                    }
                    let id = t.e.entity_id();
                    let text = t.e.read(cx).committed_text().clone();
                    let result = d.place_source_range(id, text, range, place, w, cx);
                    let opened = result.is_ok();
                    if let Some(rail) = d.window_mentions.get_mut(&h.window_id()) {
                        rail.error = result.err();
                    }
                    if opened && matches!(place, crate::search_panel::SearchPlace::Split { .. }) {
                        w.activate_window();
                    }
                    cx.notify();
                });
            });
        });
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
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn window_link_menu(
        &self,
        button: Stateful<Div>,
        h: AnyWindowHandle,
        token: Arc<()>,
        index: &Index,
        group: usize,
        at: Option<usize>,
        row: &vault::Outgoing,
        cx: &Context<Self>,
    ) -> AnyElement {
        use crate::sidebar::link_menu::{self, Action};
        let desk = cx.weak_entity();
        let filter = index.input.read(cx).value();
        let start = index.link_start;
        let Some(source) = self.rail_source(h, &token, cx) else {
            return button.into_any_element();
        };
        let origin = (desk.clone(), source.n.path.clone());
        link_menu::menu(
            button,
            self.appearance.language,
            row,
            origin,
            at.is_some(),
            move |action, _, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if d.mcp_dialog_open()
                        || d.jump_busy(cx)
                        || cx.has_active_drag()
                        || d.rail_source(h, &token, cx).is_none()
                    {
                        return;
                    }
                    let Some(r) = d.window_mentions.get(&h.window_id()) else {
                        return;
                    };
                    let index = &r.index[RightTab::Outgoing];
                    if index.links_folded
                        || index.input.read(cx).value() != filter
                        || index.link_start != start
                        || !index
                            .outgoing(&index.filter(cx))
                            .skip(start)
                            .take(index.limit)
                            .any(|(i, _)| i == group)
                        || at.is_some_and(|j| {
                            !index.expanded.is_some_and(|(i, first)| {
                                i == group && (first..first + EXCERPTS).contains(&j)
                            })
                        })
                    {
                        return;
                    }
                    let Some(link) = index.links.get(group) else {
                        return;
                    };
                    match action {
                        Action::Web(opening) => {
                            d.rail_web(h, token.clone(), link.target.clone(), opening, cx)
                        }
                        Action::Follow(mode) => {
                            d.rail_link(h, token.clone(), link.target.clone(), mode, cx)
                        }
                        Action::Source(opening) => {
                            let Some(hit) = at.and_then(|j| link.location(&index.text, j)) else {
                                return;
                            };
                            if let Some(range) = hit.selection_in(&index.text) {
                                d.rail_occurrence(h, token.clone(), hit.row, range, opening, cx);
                            }
                        }
                        Action::Copy(part) => {
                            if link_menu::copy(link, &index.text, at, part, cx).is_some() {
                                d.search_panel.match_copy = None;
                            }
                        }
                    }
                });
            },
        )
    }

    fn rail_web(
        &self,
        h: AnyWindowHandle,
        token: Arc<()>,
        url: String,
        opening: crate::search_panel::SearchOpen,
        cx: &mut Context<Self>,
    ) {
        let main = self.settings_owner;
        let desk = cx.weak_entity();
        let group = Arc::downgrade(&self.main_links[0].group);
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, w, cx| {
                let _ = desk.update(cx, |d, cx| {
                    if d.rail_source(h, &token, cx).is_none()
                        || !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group))
                    {
                        return;
                    }
                    let Some(rail) = d.window_mentions.get(&h.window_id()) else {
                        return;
                    };
                    let index = &rail.index[RightTab::Outgoing];
                    if !index.links_folded
                        && index
                            .outgoing(&index.filter(cx))
                            .skip(index.link_start)
                            .take(index.limit)
                            .any(|(_, link)| link.target == url)
                    {
                        d.launch_viewer_link(&url, true, opening, w, cx);
                    }
                });
            });
        });
    }

    fn rail_link(
        &self,
        h: AnyWindowHandle,
        token: Arc<()>,
        link: String,
        opening: crate::navigation::LinkOpen,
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
                let cmd = opening.command(path, link);
                view.update(cx, |p, cx| p.route_from(cmd, None, Some(token), w, cx));
            });
        });
    }
}

fn other(e: &ClickEvent) -> bool {
    crate::hotkeys::primary(e.modifiers())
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
            let Some(kind) = r.index.matching(token) else {
                return;
            };
            apply(&mut r.index[kind]);
            cx.notify();
        }
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn reference_view(
        &self,
        h: AnyWindowHandle,
        host: AnyWindowHandle,
        r: &Rail,
        kind: RightTab,
        t: &Tab,
        reader: Option<&reader::Reader>,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let index = &r.index[kind];
        let mut body = div().flex().flex_col().flex_1().min_h_0().gap_1();
        body = if kind == RightTab::Outgoing {
            body.child(self.outgoing_filter_bar(&index.input))
        } else {
            body.child(Input::new(&index.input))
        };
        let Some(s) = index
            .source
            .as_ref()
            .filter(|s| index.pending.is_none() && s.matches(t, kind, cx))
        else {
            return body.child(lang.text("Обновление…", "Updating…"));
        };
        if let Some(message) = &r.error {
            body = body.child(message.clone());
        }
        let mut list = div()
            .id(("window-references", index.input.entity_id()))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&index.scroll);
        let query = index.filter(cx);
        let hover = self.chrome_hover();
        let accent = self.accent();
        let mut count = 0;
        if kind == RightTab::Outgoing {
            let stamp = s.token.clone();
            let folded = index.links_folded;
            body = body.child(
                self.outgoing_heading(index.outgoing_count(&query), folded)
                    .on_click(cx.listener(move |d, _, _, cx| {
                        cx.stop_propagation();
                        if !d.jump_busy(cx) && !cx.has_active_drag() {
                            d.index_action(h, &stamp, cx, |x| x.fold_links(!folded));
                        }
                    })),
            );
            if folded {
                list = list.child(self.window_suggestions(h, host, r, t, &s.token, cx));
                return body.child(list);
            }
        }
        if matches!(
            kind,
            RightTab::Outgoing | RightTab::Footnotes | RightTab::Properties
        ) && index.link_start > 0
        {
            let stamp = s.token.clone();
            list = list.child(
                div()
                    .id("earlier-references")
                    .py_1()
                    .cursor_pointer()
                    .text_color(accent)
                    .child(lang.text("← Ранее", "← Previous"))
                    .on_click(cx.listener(move |d, _, _, cx| {
                        d.index_action(h, &stamp, cx, |x| {
                            x.link_start = x.link_start.saturating_sub(x.limit);
                            x.expanded = None;
                            x.link_cursor.select(None);
                            x.scroll.set_offset(point(px(0.), px(0.)));
                        });
                    })),
            );
        }
        if kind == RightTab::Properties {
            let (header, rows, total) =
                self.property_rows(h, index, s, t, reader.is_none(), &query, cx);
            body = body.child(header);
            list = list.children(rows);
            count = total.saturating_sub(index.link_start);
        } else if kind == RightTab::Footnotes {
            let (buttons, rows, total) =
                self.footnote_rows(h, index, s, reader.is_none(), &query, cx);
            body = body.child(buttons);
            list = list.children(rows);
            count = total.saturating_sub(index.link_start);
        } else if kind == RightTab::Outline {
            let tree = &index.tree;
            let token = s.token.clone();
            let buffer = !s.saved_outline;
            let writable = query.is_empty()
                && Target::current(self, h) == Some(Target::Editor(s.id))
                && t.in_window(h)
                && t.conflict.is_none()
                && !t.opening
                && t.e.read(cx).is_editable()
                && !t.e.read(cx).is_composing()
                && reader.is_none_or(|r| !r.loading && r.error.is_none() && r.revision == t.n.rev)
                && (!buffer || (reader.is_none() && !t.picture_paste.pending()))
                && buffer == (t.e.read(cx).value().as_ref() != t.n.text);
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
                body = body.child(lang.text(
                    "Для переноса откройте исходную вкладку в режиме редактирования",
                    "Open the original tab in editing mode to move sections",
                ));
            }
            let open_token = s.token.clone();
            let owner = s.id;
            let mut outline_tools = div().flex().items_center().gap_1();
            if let Some(editor) = self.outline_target(h, owner, cx) {
                outline_tools = outline_tools.child(
                    div()
                        .id("window-heading-picker")
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .child(lang.text("Все заголовки", "All headings"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            let desk = cx.weak_entity();
                            let token = open_token.clone();
                            cx.defer(move |cx| {
                                let _ = h.update(cx, |_, w, cx| {
                                    if !desk
                                        .read_with(cx, |d, cx| {
                                            d.rail_source(h, &token, cx).is_some()
                                                && d.outline_target(h, owner, cx) == Some(editor)
                                        })
                                        .unwrap_or(false)
                                    {
                                        return;
                                    }
                                    if let Ok(view) =
                                        Root::read(w, cx).view().clone().downcast::<Popout>()
                                    {
                                        view.update(cx, |p, cx| {
                                            p.window_command(
                                                Cmd::GoToHeading,
                                                palette::Source::Key(false),
                                                w,
                                                cx,
                                            )
                                        });
                                    }
                                });
                            });
                        })),
                );
            }
            if tree.visible("").next().is_some() {
                outline_tools = outline_tools.child(self.outline_copy_menu(
                    s.id,
                    s.token.clone(),
                    Some(h),
                    &index.input,
                    cx,
                ));
            }
            if query.is_empty() && tree.visible("").any(|(i, _)| tree.parent(i)) {
                outline_tools = outline_tools.child(
                    self.outline_fold_all("fold-window-outline", tree.folded.is_empty())
                        .on_click(cx.listener(move |d, _, _, cx| {
                            d.index_action(h, &token, cx, |x| x.tree.toggle(None))
                        })),
                );
            }
            body = body.child(outline_tools);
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
                    lang,
                    move |desk, action, cx| {
                        desk.index_action(h, &stamp, cx, |index| {
                            index.tree.follow_action(action, index.limit, &index.scroll)
                        })
                    },
                    cx,
                ));
            }
            if !query.is_empty() && start > 0 {
                let stamp = s.token.clone();
                list = list.child(
                    div()
                        .id("earlier-outline-results")
                        .py_1()
                        .cursor_pointer()
                        .text_color(accent)
                        .child(lang.text("← Ранее", "← Previous"))
                        .on_click(cx.listener(move |d, _, _, cx| {
                            d.index_action(h, &stamp, cx, |index| {
                                index.tree.earlier_matches(index.limit, &index.scroll)
                            })
                        })),
                );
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
                        self.outline_arrow(
                            ("fold-heading", i),
                            &heading.title,
                            tree.folded.contains(&i),
                        )
                        .on_click(cx.listener(
                            move |d, e: &ClickEvent, _, cx| {
                                d.index_action(h, &token, cx, |x| {
                                    x.tree.toggle_branch(i, e.modifiers().shift)
                                })
                            },
                        )),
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
                                    buffer,
                                    main: None,
                                    owner: s.id,
                                    revision: t.n.rev.clone(),
                                    title: title.clone(),
                                    row: line,
                                    end: heading.end,
                                    max_level: tree.max_section_level(i),
                                    level: heading.level,
                                    window: Some((h.window_id(), token.clone(), reader.is_some())),
                                };
                                let hover_target = dest.clone();
                                element
                                    .on_drag(dest.clone(), |item, _, w, cx| item.preview(w, cx))
                                    .drag_over::<outline::DragHeading>(move |d, source, w, _| {
                                        if source.row == line {
                                            d
                                        } else if !source
                                            .accepts_window(&hover_target, w.modifiers().alt)
                                        {
                                            d.text_color(rgb(0xe07080))
                                        } else if source.row < line {
                                            d.border_b_2().border_color(accent)
                                        } else {
                                            d.border_t_2().border_color(accent)
                                        }
                                    })
                                    .on_drop(cx.listener(
                                        move |d, source: &outline::DragHeading, w, cx| {
                                            d.drop_window_heading(
                                                source,
                                                &dest,
                                                outline::drop_options(w),
                                                w,
                                                cx,
                                            );
                                        },
                                    ))
                            })
                            .flex_1()
                            .min_w_0()
                            .py_1()
                            .px_1()
                            .rounded_sm()
                            .role(Role::Button)
                            .aria_label(title.clone())
                            .when(tree.choice() == Some(i), |d| {
                                d.bg(self.panel_active()).border_l_2().border_color(accent)
                            })
                            .when(tree.choice() != Some(i) && cursor == Some(i), |d| {
                                d.bg(self.panel_active()).text_color(accent)
                            })
                            .truncate()
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover))
                            .child(self.outline_title(&title, &query))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(format!(
                                    "{} · {} {}{}",
                                    title,
                                    lang.text("строка", "line"),
                                    line + 1,
                                    if writable {
                                        lang.text(
                                            " · Alt/Option для смены уровня · Shift для обновления ссылок в заметке",
                                            " · Hold Alt/Option to match the target level · Shift to update links in this note",
                                        )
                                    } else {
                                        ""
                                    }
                                ))
                                .build(w, cx)
                            })
                            .on_click(cx.listener(move |d, e: &ClickEvent, _, cx| {
                                if let Some(t) = d.rail_source(h, &token, cx) {
                                    if let Some(tree) = d.window_outline_tree(h) {
                                        tree.clear_choice();
                                    }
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
                            .context_menu(move |menu, w, cx| origin.menu(menu, &desk, line, w, cx)),
                    ),
                );
            }
        } else {
            let filter = vault::OutgoingFilter::new(&query);
            for (i, link) in index
                .outgoing(&query)
                .skip(index.link_start)
                .take(index.limit + 1)
            {
                count += 1;
                if count > index.limit {
                    break;
                }
                let open = index.expanded.filter(|(k, _)| *k == i);
                let hit = filter.context_hit(link, &index.text).unwrap_or_default();
                let first_page = hit - hit % EXCERPTS;
                let toggle = s.token.clone();
                let token = s.token.clone();
                let label = link.label.clone();
                let target = link.target.clone();
                let tip = target.clone();
                list = list.child(
                    index.link_cursor.row(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .id(("window-expand-link", i))
                                    .role(Role::Button)
                                    .aria_label(format!(
                                        "{} · {}",
                                        lang.text("Упоминания", "Mentions"),
                                        label
                                    ))
                                    .rounded_sm()
                                    .hover(move |d| d.bg(hover))
                                    .p_1()
                                    .cursor_pointer()
                                    .child(if open.is_some() { "▾" } else { "▸" })
                                    .on_click(cx.listener(move |d, _, _, cx| {
                                        d.index_action(h, &toggle, cx, |x| {
                                            x.link_cursor.select(None);
                                            x.expanded = open.is_none().then_some((i, first_page))
                                        })
                                    })),
                            )
                            .child(
                                div()
                                    .id(("window-follow", i))
                                    .role(Role::Button)
                                    .aria_label(format!(
                                        "{} · {}",
                                        lang.text("Перейти", "Go to"),
                                        target
                                    ))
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
                                        gpui_component::tooltip::Tooltip::new(tip.clone())
                                            .build(w, cx)
                                    })
                                    .on_click(cx.listener(move |d, e: &ClickEvent, _, cx| {
                                        d.rail_link(
                                            h,
                                            token.clone(),
                                            target.clone(),
                                            crate::navigation::LinkOpen::from_modifiers(
                                                e.modifiers(),
                                                false,
                                            ),
                                            cx,
                                        )
                                    }))
                                    .map(|btn| {
                                        self.window_link_menu(
                                            btn,
                                            h,
                                            s.token.clone(),
                                            index,
                                            i,
                                            None,
                                            link,
                                            cx,
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(self.muted_text())
                                    .child(link.count.to_string()),
                            ),
                        (i, None),
                        &index.scroll,
                        self,
                    ),
                );
                if let Some((_, offset)) = open {
                    list = list.child(self.outgoing_details_header(&s.path, link, offset));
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
                            index.link_cursor.row(
                                div().child(
                                    div()
                                        .id(("window-occurrence", j))
                                        .role(Role::Button)
                                        .aria_label(label.clone())
                                        .ml_3()
                                        .py_1()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .hover(move |d| d.bg(hover))
                                        .whitespace_normal()
                                        .child(self.link_excerpt(&hit))
                                        .on_click(cx.listener(move |d, e: &ClickEvent, _, cx| {
                                            let Some(r) = d.window_mentions.get(&h.window_id())
                                            else {
                                                return;
                                            };
                                            if let Some(range) =
                                                hit.selection_in(&r.index[kind].text)
                                            {
                                                d.rail_occurrence(
                                                    h,
                                                    token.clone(),
                                                    hit.row,
                                                    range,
                                                    crate::sidebar::link_menu::source_open(
                                                        e.modifiers(),
                                                    ),
                                                    cx,
                                                );
                                            }
                                        }))
                                        .map(|btn| {
                                            self.window_link_menu(
                                                btn,
                                                h,
                                                s.token.clone(),
                                                index,
                                                i,
                                                Some(j),
                                                link,
                                                cx,
                                            )
                                        }),
                                ),
                                (i, Some(j)),
                                &index.scroll,
                                self,
                            ),
                        );
                    }
                    if link.count > EXCERPTS {
                        let mut pager = div().flex().gap_2().justify_center().child(format!(
                            "{}–{} {} {}",
                            offset + 1,
                            end,
                            lang.text("из", "of"),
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
                                                x.link_cursor.select(None);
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
                lang.text("Нет совпадений", "No matches")
            } else if kind == RightTab::Outline {
                lang.text("Нет заголовков", "No headings")
            } else if kind == RightTab::Properties {
                lang.text("В этой заметке нет свойств", "No properties in this note")
            } else if kind == RightTab::Footnotes {
                lang.text("В этой заметке нет сносок", "No footnotes in this note")
            } else {
                lang.text("Нет ссылок", "No links")
            });
        } else if count > index.limit {
            let token = s.token.clone();
            list = list.child(
                div()
                    .id("more-window-references")
                    .py_2()
                    .cursor_pointer()
                    .text_color(accent)
                    .child(lang.text("Показать ещё", "Show more"))
                    .on_click(cx.listener(move |d, _, _, cx| {
                        d.index_action(h, &token, cx, |x| x.limit += PAGE)
                    })),
            );
        }
        if kind == RightTab::Outgoing {
            list = list.child(self.window_suggestions(h, host, r, t, &s.token, cx));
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
            .read_with(cx, |d, cx| d.catalog_window_focused(w, cx))
            .unwrap_or(false)
        {
            let _ = self.desk.update(cx, |d, cx| d.catalog_key(e, w, cx));
            return true;
        }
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
                .is_some_and(|r| r.focused_reference(w, cx).is_some())
        }) else {
            return false;
        };
        let editing = self.id.is_some_and(|id| !self.readers.contains_key(&id));
        let _ = self.desk.update(cx, |d, cx| {
            let Some(r) = d.window_mentions.get(&h.window_id()) else {
                return;
            };
            let Some(kind) = r.focused_reference(w, cx) else {
                return;
            };
            if r.index[kind].input.read(cx).is_composing() {
                return;
            }
            if matches!(
                kind,
                RightTab::Outgoing | RightTab::Footnotes | RightTab::Properties
            ) {
                let index = &r.index[kind];
                let input = index.input.clone();
                let empty = input.read(cx).value().is_empty();
                if kind == RightTab::Outgoing
                    && let Some(p) = r.suggestions.as_ref()
                    && let Some(cmd) = p.key_command(e)
                    && let Some(s) = &index.source
                {
                    w.prevent_default();
                    cx.stop_propagation();
                    if !cx.has_active_drag() && !d.jump_busy(cx) {
                        d.window_suggestion_key(
                            self.owner,
                            s.token.clone(),
                            p.stamp(),
                            cmd,
                            e.keystroke.modifiers,
                            w,
                            cx,
                        );
                    }
                    return;
                }
                if kind == RightTab::Outgoing
                    && r.suggestions.as_ref().is_some_and(|p| p.reserves_key(e))
                {
                    w.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if kind == RightTab::Outgoing
                    && let Some(fold) = link_cursor::fold_key(e, empty, index.links_folded)
                {
                    w.prevent_default();
                    cx.stop_propagation();
                    if !e.is_held
                        && !d.jump_busy(cx)
                        && !cx.has_active_drag()
                        && let Some(s) = &index.source
                    {
                        let stamp = s.token.clone();
                        d.index_action(h, &stamp, cx, |x| x.fold_links(fold));
                    }
                    return;
                }
                if let Some(direction) = link_cursor::direction(e, empty) {
                    w.prevent_default();
                    cx.stop_propagation();
                    if !cx.has_active_drag()
                        && let Some(s) = &index.source
                    {
                        let stamp = s.token.clone();
                        let query = index.filter(cx);
                        d.index_action(h, &stamp, cx, |x| {
                            x.enter = None;
                            if kind == RightTab::Properties {
                                if let Some(fields) =
                                    x.fields.as_ref().and_then(|s| s.fields.as_ref().ok())
                                    && let Some(step) = crate::properties::rows::step(
                                        fields,
                                        &query,
                                        &x.link_cursor,
                                        x.link_start,
                                        x.limit,
                                        x.expanded,
                                        &x.scroll,
                                        direction,
                                    )
                                {
                                    x.apply_step(step);
                                }
                                return;
                            }
                            if kind == RightTab::Footnotes {
                                if let Some(step) = x.notes.step(
                                    &query,
                                    &x.link_cursor,
                                    x.link_start,
                                    x.limit,
                                    x.expanded,
                                    &x.scroll,
                                    direction,
                                ) {
                                    x.apply_step(step);
                                }
                                return;
                            }
                            let ids = x.outgoing(&query).map(|(i, _)| i).collect::<Vec<_>>();
                            if let Some(step) = x.link_cursor.step(
                                &x.links,
                                &x.text,
                                &query,
                                &ids,
                                x.link_start,
                                x.limit,
                                x.expanded,
                                &x.scroll,
                                direction,
                            ) {
                                x.apply_step(step);
                            }
                        });
                    }
                    return;
                }
                if e.keystroke.key == "escape" && !empty {
                    w.prevent_default();
                    cx.stop_propagation();
                    input.update(cx, |q, cx| q.set_value("", w, cx));
                    if let Some(rail) = d.window_mentions.get_mut(&h.window_id()) {
                        rail.index[kind].reset_list();
                    }
                    cx.notify();
                    return;
                }
            }
            if kind == RightTab::Outline {
                let index = &r.index[kind];
                let input = index.input.clone();
                if let Some(direction) =
                    outline::outline_direction(e, input.read(cx).value().is_empty())
                {
                    w.prevent_default();
                    cx.stop_propagation();
                    if !cx.has_active_drag()
                        && let Some(s) = &index.source
                    {
                        let stamp = s.token.clone();
                        let query = index.filter(cx);
                        d.index_action(h, &stamp, cx, |index| {
                            let current = index.tree.keyboard_cursor();
                            let _ = index.tree.navigate(
                                &query,
                                direction,
                                index.limit,
                                &index.scroll,
                                current,
                            );
                        });
                    }
                    return;
                }
                if e.keystroke.key == "escape" && !input.read(cx).value().is_empty() {
                    w.prevent_default();
                    cx.stop_propagation();
                    input.update(cx, |q, cx| q.set_value("", w, cx));
                    d.reset_window_outline_filter(h);
                    cx.notify();
                    return;
                }
            }
            match e.keystroke.key.as_str() {
                "escape" => {
                    if kind == RightTab::Outline {
                        r.index[kind].tree.clear_choice();
                    } else if matches!(
                        kind,
                        RightTab::Outgoing | RightTab::Footnotes | RightTab::Properties
                    ) && let Some(rail) = d.window_mentions.get_mut(&h.window_id())
                    {
                        rail.index[kind].enter = None;
                        rail.index[kind].link_cursor.select(None);
                        cx.notify();
                    }
                    d.focus_window_note(w, cx)
                }
                "enter" if !e.is_held => {
                    let modifiers = e.keystroke.modifiers;
                    d.sync_rail_index(w, cx);
                    let Some(r) = d.window_mentions.get_mut(&h.window_id()) else {
                        return;
                    };
                    if !r.index[kind].focused(w, cx) {
                        return;
                    }
                    if r.index[kind].pending.is_some() {
                        r.index[kind].enter =
                            Some(sidebar::Enter::new(&r.index[kind].input, modifiers, w, cx));
                    } else {
                        d.open_first_reference(h, kind, modifiers, editing, cx);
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
    fn property_rail_writable(&self, h: AnyWindowHandle, s: &Source, cx: &App) -> bool {
        Target::current(self, h) == Some(Target::Editor(s.id))
            && self.window_tab(h).is_some_and(|t| {
                t.in_window(h)
                    && t.conflict.is_none()
                    && !t.opening
                    && t.e.read(cx).is_editable()
                    && !t.e.read(cx).is_composing()
            })
    }
    fn open_first_reference(
        &self,
        h: AnyWindowHandle,
        kind: RightTab,
        modifiers: Modifiers,
        editing: bool,
        cx: &mut Context<Self>,
    ) {
        let duplicate = crate::hotkeys::primary(modifiers);
        let Some(r) = self.window_mentions.get(&h.window_id()) else {
            return;
        };
        if self.jump_busy(cx) {
            return;
        }
        let index = &r.index[kind];
        if kind == RightTab::Outgoing && index.links_folded {
            return;
        }
        let Some(s) = &index.source else {
            return;
        };
        let token = s.token.clone();
        if self.rail_source(h, &token, cx).is_none() {
            return;
        }
        let q = index.filter(cx);

        if kind == RightTab::Outline {
            if let Some(heading) = index.tree.first_on_page(&q) {
                index.tree.clear_choice();
                let at = s.text.line_to_byte_idx(heading.row, LineType::LF);
                self.rail_position(h, token, heading.row as u32, at..at, duplicate, cx);
            }
        } else if kind == RightTab::Properties {
            use crate::properties::rows::{self, Event};
            let Some(src) = &index.fields else { return };
            let Ok(fields) = &src.fields else { return };
            let writable = editing && self.property_rail_writable(h, s, cx);
            match rows::selected(
                fields,
                &q,
                &index.link_cursor,
                index.link_start,
                index.limit,
                crate::sidebar::link_menu::source_open(modifiers),
                writable,
            ) {
                Some(Event::Source(row, opening)) => self.property_position(h, s, row, opening, cx),
                Some(Event::Edit(key, op, check)) => {
                    self.edit_window_property(h, src.clone(), key, op, check, cx)
                }
                _ => {}
            }
        } else if kind == RightTab::Footnotes {
            use crate::footnotes::rows::Action;
            match index.notes.action(
                &q,
                &index.link_cursor,
                index.link_start,
                index.limit,
                modifiers,
            ) {
                Some(Action::Place(row, range, place)) => self.rail_occurrence(
                    h,
                    token,
                    row,
                    range,
                    crate::search_panel::SearchOpen::Place(place),
                    cx,
                ),
                Some(Action::Duplicate(row, range)) => {
                    self.rail_position(h, token, row, range, true, cx)
                }
                Some(Action::Jump(row, range, edit)) => {
                    self.note_position(h, token, row, range, edit, cx)
                }
                _ => {}
            }
        } else if let Some((i, link)) = index
            .outgoing(&q)
            .skip(index.link_start)
            .take(index.limit)
            .find(|(i, _)| index.link_cursor.selected.is_none_or(|(id, _)| *i == id))
        {
            if let Some((_, Some(j))) = index.link_cursor.selected {
                if index
                    .expanded
                    .is_some_and(|(id, start)| id == i && (start..start + EXCERPTS).contains(&j))
                    && let Some(hit) = link.location(&index.text, j)
                    && let Some(range) = hit.selection_in(&index.text)
                {
                    self.rail_occurrence(
                        h,
                        token,
                        hit.row,
                        range,
                        crate::sidebar::link_menu::source_open(modifiers),
                        cx,
                    );
                }
            } else {
                self.rail_link(
                    h,
                    token,
                    link.target.clone(),
                    crate::navigation::LinkOpen::from_modifiers(modifiers, false),
                    cx,
                );
            }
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
            || self
                .window_mentions
                .get(&h.window_id())?
                .index
                .matching(token)
                != Some(RightTab::Outline)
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
        options: vault::SectionDrop,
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
            if !source.accepts_window(dest, options.match_level)
                || !self
                    .rail_source(h, token, cx)
                    .is_some_and(|t| t.e.entity_id() == source.owner && t.in_window(h))
                || !self.window_mentions.get(window).is_some_and(|r| {
                    r.shows(RightTab::Outline)
                        && r.index.matching(token) == Some(RightTab::Outline)
                        && r.index[RightTab::Outline].filter(cx).is_empty()
                })
            {
                return Err(
                    "Перенос отменён · проверьте исходную заметку и уровни подразделов".into(),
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
            if source.buffer {
                if *reading {
                    return Err("Для переноса откройте редактор".into());
                }
                self.move_draft_section(source, dest.row, options, w, cx)?;
                view.update(cx, |p, cx| {
                    p.card_history = None;
                    p.format_error = None;
                    cx.notify();
                });
                return Ok(());
            }
            let step = self.move_section_for(
                id,
                &source.revision,
                (source.row, dest.row),
                options,
                w,
                cx,
            )?;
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

    pub(crate) fn record_window_section(
        &mut self,
        window: AnyWindowHandle,
        id: EntityId,
        change: outline::Transition,
    ) {
        if let Some(rail) = self.window_mentions.get_mut(&window.window_id()) {
            let index = &mut rail.index[RightTab::Outline];
            if index.source.as_ref().is_some_and(|s| s.id == id) {
                index.tree.record_section(change);
            }
        }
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
            .filter(|r| r.shows(RightTab::Outline))
            .ok_or("Open Outline in the requested window")?;
        let index = &rail.index[RightTab::Outline];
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
            pinned: rail.pinned_to(RightTab::Outline, s.id),
            saved,
            current: row.and_then(|row| index.tree.at_row(row)),
            dirty_hash: (!saved).then(|| crate::mcp_session::digest_hex(&s.text.to_string())),
        })
    }
    // Programmatic set_value suppresses the input Change subscription.
    pub(crate) fn reset_window_outline_filter(&mut self, h: AnyWindowHandle) {
        if let Some(rail) = self.window_mentions.get_mut(&h.window_id()) {
            rail.index[RightTab::Outline].reset_list();
        }
    }

    pub(crate) fn window_outline_tree(&self, h: AnyWindowHandle) -> Option<&outline::Tree> {
        Some(&self.window_mentions.get(&h.window_id())?.index[RightTab::Outline].tree)
    }
    pub(crate) fn window_outline_parts(
        &mut self,
        h: AnyWindowHandle,
    ) -> Option<(&mut outline::Tree, &mut usize)> {
        let index = &mut self.window_mentions.get_mut(&h.window_id())?.index[RightTab::Outline];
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
            .filter(|r| {
                r.shows(RightTab::Outline) && r.index.matching(&token) == Some(RightTab::Outline)
            })
            .and_then(|r| r.index[RightTab::Outline].source.as_ref())
            .ok_or("Outline closed")?;
        if let Some(tree) = self.window_outline_tree(h) {
            tree.clear_choice();
        }
        let at = s.text.line_to_byte_idx(row, LineType::LF);
        self.rail_position(h, token, row as u32, at..at, duplicate, cx);
        Ok(())
    }
    pub(crate) fn window_reference_pin(
        &mut self,
        h: AnyWindowHandle,
        kind: RightTab,
        pin: Option<EntityId>,
        cx: &mut Context<Self>,
    ) {
        if let Some(rail) = self.window_mentions.get_mut(&h.window_id()) {
            rail.set_pin(kind, pin);
        }
        self.watch_backlinks(cx);
    }
}

impl Desk {
    pub(crate) fn window_suggestion_current(
        &self,
        h: AnyWindowHandle,
        stamp: &Arc<()>,
        cx: &App,
    ) -> bool {
        let Some(r) = self.window_mentions.get(&h.window_id()) else {
            return false;
        };
        let index = &r.index[RightTab::Outgoing];
        let (Some(panel), Some(source)) = (&r.suggestions, &index.source) else {
            return false;
        };
        self.has_window(h)
            && !panel.folded()
            && Arc::ptr_eq(stamp, &panel.stamp())
            && !index.input.read(cx).is_composing()
            && self
                .rail_source(h, &source.token, cx)
                .is_some_and(|t| panel.valid_buffer(self, t, cx))
    }

    pub(super) fn suggestion_source(&self, h: AnyWindowHandle, cx: &App) -> Option<Arc<()>> {
        let r = self.window_mentions.get(&h.window_id())?;
        let source = r.index[RightTab::Outgoing].source.as_ref()?;
        let t = self.rail_source(h, &source.token, cx)?;
        (r.shows(RightTab::Outgoing)
            && !r.index[RightTab::Outgoing].input.read(cx).is_composing()
            && !t.e.read(cx).is_composing())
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
        let kind = match a.get("panel") {
            Some(p) if p == "properties" => RightTab::Properties,
            Some(p) if p == "footnotes" => RightTab::Footnotes,
            Some(p) if p == "outgoing" => RightTab::Outgoing,
            Some(_) => return Err("Unknown reference panel"),
            None => [Some(r.kind), r.companion]
                .into_iter()
                .flatten()
                .find(|k| {
                    matches!(
                        k,
                        RightTab::Footnotes | RightTab::Outgoing | RightTab::Properties
                    )
                })
                .ok_or("Open footnotes, properties or outgoing in the requested window")?,
        };
        if !r.shows(kind) || kind == RightTab::Properties && r.catalog.active {
            return Err("Requested reference panel is hidden");
        }
        let index = &r.index[kind];
        let source = index.source.as_ref().ok_or(WAIT)?;
        let token = source.token.clone();
        let t = self.rail_source(h, &token, cx).ok_or(WAIT)?;
        let indices;
        let data = match kind {
            RightTab::Properties => {
                let fields = index
                    .fields
                    .as_ref()
                    .ok_or(WAIT)?
                    .fields
                    .as_ref()
                    .map_err(|_| "Cannot display YAML properties")?;
                indices = crate::properties::rows::indices(fields, &index.filter(cx));
                Data::Properties(
                    fields,
                    &indices,
                    super::selected_note(self, w, cx, source.id, false)
                        && self.property_rail_writable(h, source, cx)
                        && !fields.iter().any(|f| f.read_only),
                )
            }
            RightTab::Footnotes => Data::Notes(&index.notes, &source.text),
            RightTab::Outgoing => {
                indices = index
                    .outgoing(&index.filter(cx))
                    .map(|(i, _)| i)
                    .collect::<Vec<_>>();
                Data::Links(
                    &index.text,
                    &index.links,
                    &indices,
                    index.links_folded,
                    crate::tree_style::Style::new(self).describe_heading(),
                )
            }
            _ => return Err("Open footnotes, properties or outgoing in the requested window"),
        };
        let panel = refs::Panel {
            active: self.window_tab(h).map(|t| t.e.entity_id()),
            path: &t.n.path,
            source: &index.list_stamp,
            input: &index.input,
            scroll: &index.scroll,
            pinned: r.pinned_to(kind, source.id),
            cursor: Some(&index.link_cursor),
            start: index.link_start,
            limit: index.limit,
            paged: false,
            expanded: index.expanded,
            data,
        };
        match session.dispatch(panel, self, name, a, w, cx)? {
            Effect::Done(reply) => {
                if name == "desktop_reference_control" && a["operation"] == "copyResult" {
                    self.search_panel.match_copy = None;
                }
                if name == "desktop_reference_control" && a["operation"] == "filter" {
                    self.index_action(h, &token, cx, |x| x.reset_list());
                }
                return Ok(reply);
            }
            Effect::Property(event) => {
                use crate::properties::rows::Event;
                match event {
                    Event::Navigate(route) => {
                        if t.conflict.is_some() {
                            return Err(WAIT);
                        }
                        self.defer_rail_property_navigation(h, token, route, cx);
                    }
                    Event::Inspect(request) => {
                        let fields = index
                            .fields
                            .as_ref()
                            .ok_or(WAIT)?
                            .fields
                            .as_ref()
                            .map_err(|_| WAIT)?;
                        let intent = request.resolve(fields);
                        return self.inspect_panel_property(intent, Some((h, token)), w, cx);
                    }
                    Event::Source(row, opening) => {
                        self.property_position(h, source, row, opening, cx)
                    }
                    Event::Edit(key, op, check) => self.edit_window_property(
                        h,
                        index.fields.clone().ok_or(WAIT)?,
                        key,
                        op,
                        check,
                        cx,
                    ),
                    Event::Page(i, to) => self.index_action(h, &token, cx, |x| {
                        x.link_cursor.select(None);
                        x.expanded = Some((i, to));
                    }),
                }
            }
            Effect::Fold(folded) => self.index_action(h, &token, cx, |x| x.fold_links(folded)),
            Effect::Navigate(step) => self.index_action(h, &token, cx, |x| x.apply_step(step)),
            Effect::Pin(on) => self.window_reference_pin(h, kind, on.then_some(source.id), cx),
            Effect::More => self.index_action(h, &token, cx, |x| x.limit += PAGE),
            Effect::Details(i, start) => self.index_action(h, &token, cx, |x| {
                x.link_cursor.select(None);
                x.expanded = start.map(|j| (i, j));
            }),
            Effect::Note(Action::Page(i, to)) => self.index_action(h, &token, cx, |x| {
                x.link_cursor.select(None);
                x.expanded = Some((i, to))
            }),
            Effect::Note(Action::Jump(row, range, edit)) => {
                self.note_position(h, token, row, range, edit, cx)
            }
            Effect::Note(Action::Copy(range)) => {
                let text = source.text.clone();
                return self.copy_footnote_range(&text, range, cx);
            }
            Effect::Note(Action::Place(row, range, place)) => self.rail_occurrence(
                h,
                token,
                row,
                range,
                crate::search_panel::SearchOpen::Place(place),
                cx,
            ),
            Effect::Note(Action::Duplicate(row, range)) => {
                self.rail_position(h, token, row, range, true, cx)
            }
            Effect::Web(target, opening) => self.rail_web(h, token, target, opening, cx),
            Effect::Link(target, opening) => self.rail_link(h, token, target, opening, cx),
            Effect::Hit(hit, opening) => {
                let range = hit.selection_in(&index.text).ok_or(WAIT)?;
                self.rail_occurrence(h, token, hit.row, range, opening, cx)
            }
            Effect::Page(_) => return Err(WAIT),
        }
        cx.notify();
        Ok(refs::dispatched())
    }
}
