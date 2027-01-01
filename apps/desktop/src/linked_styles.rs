use super::*;
use gpui_component::input::TextDecorationCollection;

#[derive(Clone)]
pub(crate) struct LinkedSource {
    links: Option<LinkContext>,
    writer: WeakEntity<EditorState>,
    model: std::rc::Weak<RefCell<Option<Snapshot>>>,
    light: bool,
    em: u8,
}

impl Index {
    pub(crate) fn inline_preview(&self, editor: &EditorState) -> Option<bool> {
        let model = self.0.borrow();
        let snapshot = model.as_ref()?;
        ropes_are_instances(editor.text(), &snapshot.source).then_some(snapshot.projected)
    }

    pub(crate) fn linked_source(
        &self,
        writer: &Entity<EditorState>,
        index: &Arc<Vault>,
        path: &str,
        light: bool,
        em: u8,
    ) -> LinkedSource {
        LinkedSource {
            links: LinkContext::new(index, path, light),
            writer: writer.downgrade(),
            model: Rc::downgrade(&self.0),
            em,
            light,
        }
    }
}

pub(crate) struct LinkedStyles {
    cache: Rc<RefCell<Cache>>,
    _scroll: Subscription,
}

#[derive(Clone)]
pub(crate) struct LinkedForm {
    pub(crate) media: Rc<live_media::Media>,
    height: usize,
}

impl LinkedForm {
    pub(crate) fn set_open(&self, editor: &Entity<EditorState>, open: bool, cx: &mut App) {
        if open == (self.media.property_rows.get() != 0) {
            return;
        }
        if open {
            self.media.property_scroll.set_offset(Point::default());
        }
        self.media.property_collapsed.set(!open);
        self.media
            .property_rows
            .set(if open { self.height } else { 0 });
        editor.update(cx, |e, cx| e.refresh_spacers(cx));
    }
}

#[path = "linked_fold_pointer.rs"]
mod fold_pointer;

struct Cache {
    pressed: Option<fold_pointer::Press>,
    hovered_list: Option<usize>,
    yaml: Rc<std::cell::Cell<Option<usize>>>,
    initial: bool,
    // Preserve an explicit source/preview choice across asynchronous reparses.
    yaml_choice: Option<bool>,
    hidden: bool,
    source: LinkedSource,
    layer: TextDecorationCollection,
    brackets: BracketLayer,
    matches: MatchLayer,
    media: Rc<live_media::Media>,
    aligned: RefCell<live_table::Layout>,
    visuals_changed: bool,
    visual_owner: Option<WeakEntity<Desk>>,
    last: Option<Rendered>,
    pending: Option<(u64, vault::EditorFolds)>,
    waiting: folds::DeferredFolds,
    candidates: Option<(u64, u64)>,
}

struct Rendered {
    links: Option<LinkContext>,
    hovered_list: Option<usize>,
    model: std::sync::Weak<Vec<vault::EditorCode>>,
    mirror: Rope,
    window: Range<usize>,
    light: bool,
    version: u64,
    font_generation: u64,
    em: u8,
    ready: bool,
    active: Option<Vec<Range<usize>>>,
    table_selection: Option<Range<usize>>,
    folded: Vec<gpui_component::input::FoldRange>,
    parts: projection::Parts,
    label: Option<String>,
    height: Option<usize>,
    open: bool,
    tables: Arc<Vec<vault::MarkdownRow>>,
}

impl LinkedStyles {
    pub(crate) fn new(editor: &Entity<EditorState>, source: LinkedSource, cx: &mut App) -> Self {
        let yaml = Rc::new(std::cell::Cell::new(None));
        let header = yaml.clone();
        let layer = editor.update(cx, |state, cx| {
            state.set_fold_click(move |editor, row, nested, cx| {
                let close = !editor.display_map().is_folded_at(row);
                crate::folding::set_current(editor, row, close, nested, header.get(), cx);
            });
            state.create_decorations_collection(vec![], cx)
        });
        let cache = Rc::new(RefCell::new(Cache {
            pressed: None,
            hovered_list: None,
            source,
            layer,
            brackets: BracketLayer::new(editor, cx),
            matches: MatchLayer::new(editor, cx),
            yaml,
            initial: true,
            yaml_choice: None,
            hidden: false,
            media: Rc::default(),
            aligned: RefCell::default(),
            visuals_changed: false,
            visual_owner: None,
            last: None,
            pending: None,
            waiting: Default::default(),
            candidates: None,
        }));
        let weak = Rc::downgrade(&cache);
        editor.update(cx, |field, cx| {
            let selection_cache = weak.clone();
            field.set_selection_fragments(move |text, selected, visible| {
                let cache = selection_cache.upgrade()?;
                let cache = cache.try_borrow().ok()?;
                let view = cache
                    .last
                    .as_ref()
                    .filter(|v| v.active.is_some() && ropes_are_instances(text, &v.mirror))?;
                grips::highlight(text, &view.tables, &selected, visible)
            });
            field.set_spacer_provider(Some(cache.borrow().media.clone()), cx);
            let refresh = cx.weak_entity();
            let scheduled = Rc::new(std::cell::Cell::new(false));
            field.set_row_projection(
                move |text, start, line, w| {
                    let Some(cache) = weak.upgrade() else { return };
                    let Ok(cache) = cache.try_borrow() else {
                        return;
                    };
                    if let Some(rendered) = &cache.last
                        && rendered.active.is_some()
                        && ropes_are_instances(text, &rendered.mirror)
                    {
                        let blocks = cache.media.blocks.borrow();
                        if let Ok(i) = blocks.binary_search_by_key(&start, |b| b.header.start) {
                            projection::project_block(&blocks[i].header, &rendered.parts, line, w);
                        } else {
                            projection::project_lists(
                                &rendered.parts,
                                &cache.media.inline.borrow(),
                                &cache.media.markers.borrow(),
                                rendered.label.as_deref(),
                                start,
                                line,
                                w,
                            );
                        }
                        let mut redraw = start < text.len() && !rendered.window.contains(&start);
                        if !rendered.tables.is_empty()
                            && let Some(width) = cache.media.width()
                        {
                            live_table::align(
                                &rendered.tables,
                                &cache.aligned,
                                &mut redraw,
                                start,
                                line,
                                width,
                                w,
                            );
                        }
                        if redraw && !scheduled.replace(true) {
                            let editor = refresh.clone();
                            let flag = scheduled.clone();
                            w.on_next_frame(move |_, cx| {
                                flag.set(false);
                                let _ = editor.update(cx, |_, cx| cx.notify());
                            });
                        }
                    }
                },
                cx,
            );
        });
        let handle = cache.clone();
        let scroll = cx.observe(editor, move |editor, cx| {
            editor.update(cx, |state, _| state.record_selection_step());
            handle.borrow_mut().refresh(&editor, cx);
        });
        Self {
            cache,
            _scroll: scroll,
        }
    }

    pub(crate) fn form(&self, editor: &EditorState) -> Option<LinkedForm> {
        self.cache.borrow().form(editor)
    }

    pub(crate) fn play_at(&self, field: &EditorState, position: Point<Pixels>) -> Option<usize> {
        let cache = self.cache.borrow();
        let view = cache.last.as_ref()?;
        let active = view.active.as_ref()?;
        if field.is_composing() || !ropes_are_instances(field.text(), &view.mirror) {
            return None;
        }
        let hit = field.hit_test(position)?;
        let gpui_component::input::InputHitArea::Text { offset, .. } = hit.area else {
            return None;
        };
        if hit.spacer {
            return None;
        }
        let row = hit.row?;
        let start = view.parts.partition_point(|(r, _)| r.end < offset);
        view.parts[start..]
            .iter()
            .take_while(|(r, _)| r.start <= offset)
            .find(|(r, glyph)| {
                *glyph == Some('▶')
                    && r.len() == 1
                    && !active.iter().any(|a| a.contains(&r.start))
                    && inline_contains(field, row, r, position)
            })
            .map(|(r, _)| r.start)
    }

    pub(crate) fn marker_at(&self, state: &EditorState, ev: &MouseDownEvent) -> Option<Hit> {
        if ev.button != MouseButton::Left
            || ev.click_count != 1
            || ev.modifiers.alt
            || ev.modifiers.shift
            || state.is_composing()
        {
            return None;
        }
        self.inline_at(state, ev.position, |style, start, view| {
            inline_marker_hit(style, start, view.active.as_ref()?, true, ev.modifiers)
        })
    }

    pub(crate) fn link_at(&self, state: &EditorState, position: Point<Pixels>) -> Option<String> {
        self.inline_at(state, position, |style, _, _| match style {
            LiveStyle::Link(target) => Some(target.clone()),
            _ => None,
        })
    }

    fn inline_at<T>(
        &self,
        state: &EditorState,
        position: Point<Pixels>,
        resolve: impl Fn(&LiveStyle, usize, &Rendered) -> Option<T>,
    ) -> Option<T> {
        use gpui_component::input::InputHitArea;
        let cache = self.cache.borrow();
        let view = cache.last.as_ref()?;
        if !ropes_are_instances(state.text(), &view.mirror) {
            return None;
        }
        let hit = state.hit_test(position)?;
        let InputHitArea::Text { offset, .. } = hit.area else {
            return None;
        };
        if hit.spacer
            || offset > view.mirror.len()
            || hit.row? != view.mirror.byte_to_line_idx(offset, LineType::LF)
        {
            return None;
        }
        let owner = cache.source.model.upgrade()?;
        let model = owner.borrow();
        let s = model.as_ref()?;
        if view.active.is_some() && !s.projected || !view.model.ptr_eq(&Arc::downgrade(&s.code)) {
            return None;
        }
        let line = s
            .inline_index
            .hit_scan_start(view.mirror.line_to_byte_idx(hit.row?, LineType::LF));
        let end = s.spans.partition_point(|(range, _)| range.start <= offset);
        for (r, style) in s.spans[..end]
            .iter()
            .rev()
            .take_while(|(r, _)| r.start >= line)
        {
            if offset <= r.end
                && let Some(action) = resolve(style, r.start, view)
                && inline_contains(state, hit.row?, r, position)
            {
                return Some(action);
            }
        }
        None
    }

    pub(crate) fn task_at(&self, state: &EditorState, position: Point<Pixels>) -> Option<usize> {
        if self.preview(state) != Some(true) || state.is_composing() {
            return None;
        }
        let hit = state.hit_test(position)?;
        if hit.spacer || !matches!(hit.area, gpui_component::input::InputHitArea::Text { .. }) {
            return None;
        }
        let row = hit.row?;
        let cache = self.cache.borrow();
        let tasks = cache.media.tasks.borrow();
        let task = &tasks[tasks.binary_search_by_key(&row, |t| t.row).ok()?];
        let range = task.marker..task.marker + 3;
        inline_contains(state, row, &range, position).then_some(task.marker + 1)
    }

    pub(crate) fn media(&self) -> Rc<live_media::Media> {
        self.cache.borrow().media.clone()
    }

    pub(crate) fn menu_range(
        &self,
        field: &EditorState,
        offset: Option<usize>,
    ) -> Option<Range<usize>> {
        let cache = self.cache.borrow();
        let view = cache.last.as_ref()?;
        if view.active.is_none()
            || view.tables.is_empty()
            || !ropes_are_instances(field.text(), &view.mirror)
        {
            return None;
        }
        let selected = field.selected_range();
        let bounds = || vault::table_selection_bounds(&view.tables, &selected);
        if let Some(at) = offset {
            let point = at..at;
            let (row, column) = vault::table_selection_bounds(&view.tables, &point)?;
            if field.selections().len() == 1
                && bounds()
                    .is_some_and(|(y, x)| y.contains(&row.start) && x.contains(&column.start))
            {
                return Some(selected);
            }
            return Some(point);
        }
        (field.selections().len() == 1 && bounds().is_some()).then_some(selected)
    }

    pub(crate) fn table_keys(
        &self,
        editor: WeakEntity<EditorState>,
        owner: WeakEntity<Desk>,
    ) -> Div {
        use gpui_component::input::{IndentInline, OutdentInline};
        let weak = Rc::downgrade(&self.cache);
        let arrow_editor = editor.clone();
        let arrow_cache = weak.clone();
        let enter_cache = weak.clone();
        let enter_editor = editor.clone();
        let enter_owner = owner.clone();
        let step = move |back: bool, w: &mut Window, cx: &mut App| {
            let Some(editor) = editor.upgrade() else {
                return;
            };
            let Some(cache) = weak.upgrade() else { return };
            let state = editor.read(cx);
            if !state.focus_handle(cx).is_focused(w)
                || state.is_composing()
                || state.selections().len() != 1
            {
                return;
            }
            let target = {
                let cache = cache.borrow();
                let Some(view) = cache.last.as_ref().filter(|v| {
                    v.active.is_some()
                        && !v.tables.is_empty()
                        && ropes_are_instances(state.text(), &v.mirror)
                }) else {
                    return;
                };
                live_table::editor_next(state, &view.tables, &cache.media, back)
            };
            if let Some(step) = target {
                match step {
                    live_table::Step::Select(range) => {
                        let media = cache.borrow().media.clone();
                        live_table::select_target(&editor, (range, false, false), &media, w, cx);
                    }
                    live_table::Step::Append(span) => {
                        let edit = vault::edit_table(
                            &state.value(),
                            &[(span, false)],
                            vault::TableAction::AppendRow,
                        );
                        let _ = owner.update(cx, |d, cx| match edit {
                            Ok(edit) => {
                                d.queue_link_table(
                                    cx.weak_entity(),
                                    &editor,
                                    edit,
                                    None,
                                    None,
                                    w,
                                    cx,
                                );
                            }
                            Err(e) => {
                                d.status = e;
                                cx.notify();
                            }
                        });
                    }
                }
                cx.stop_propagation();
                w.prevent_default();
            }
        };
        let reverse = step.clone();
        div()
            .capture_key_down(move |ev, w, cx| {
                let Some(key) = live_table::cell_key(ev) else {
                    return;
                };
                let Some(editor) = arrow_editor.upgrade() else {
                    return;
                };
                let Some(cache) = arrow_cache.upgrade() else {
                    return;
                };
                let target = {
                    let cache = cache.borrow();
                    let state = editor.read(cx);
                    let Some(view) = cache.last.as_ref().filter(|v| {
                        v.active.is_some() && ropes_are_instances(state.text(), &v.mirror)
                    }) else {
                        return;
                    };
                    live_table::cell_target(state, &view.tables, key, &cache.media, w, cx)
                };
                if let Some(range) = target {
                    let media = cache.borrow().media.clone();
                    live_table::select_target(&editor, range, &media, w, cx);
                }
            })
            .capture_action(move |ev: &gpui_component::input::Enter, w, cx| {
                if ev.secondary {
                    return;
                }
                let Some(editor) = enter_editor.upgrade() else {
                    return;
                };
                let Some(cache) = enter_cache.upgrade() else {
                    return;
                };
                let state = editor.read(cx);
                if !state.focus_handle(cx).is_focused(w)
                    || state.is_composing()
                    || state.selection_summary().0 != 1
                {
                    return;
                }
                let media = {
                    let cache = cache.borrow();
                    let Some(view) = cache.last.as_ref().filter(|v| {
                        v.active.is_some() && ropes_are_instances(state.text(), &v.mirror)
                    }) else {
                        return;
                    };
                    if !vault::in_cell(&view.tables, state.selected_range().start) {
                        return;
                    }
                    cache.media.clone()
                };
                let _ = enter_owner.update(cx, |d, cx| {
                    if d.review.is_some()
                        || d.move_progress.is_some()
                        || !d
                            .mirror_for(&editor)
                            .and_then(|link| link.table_editor(d, cx))
                            .is_some_and(|field| field == editor)
                    {
                        return;
                    }
                    let state = editor.read(cx);
                    let op = if ev.shift {
                        vault::TableAction::CellBreak
                    } else {
                        vault::TableAction::NextCellDown
                    };
                    let corner = live_table::Corner::capture(state, &media);
                    match corner.edit(&state.value(), state.selected_range(), op) {
                        Ok(edit) if edit.range.is_empty() && edit.text.is_empty() => {
                            if let [(span, _)] = edit.selections.as_slice() {
                                live_table::select_target(
                                    &editor,
                                    (span.clone(), false, false),
                                    &media,
                                    w,
                                    cx,
                                );
                            }
                        }
                        Ok(edit) => {
                            if !d.queue_link_table(
                                cx.weak_entity(),
                                &editor,
                                edit,
                                None,
                                None,
                                w,
                                cx,
                            ) {
                                d.status = d
                                    .appearance
                                    .language
                                    .text("Выберите ячейки заново", "Select the cells again")
                                    .into();
                                cx.notify();
                            }
                        }
                        Err(message) => {
                            d.status = message;
                            cx.notify();
                        }
                    }
                });
                cx.stop_propagation();
                w.prevent_default();
            })
            .capture_action(move |_: &IndentInline, w, cx| step(false, w, cx))
            .capture_action(move |_: &OutdentInline, w, cx| reverse(true, w, cx))
    }

    pub(crate) fn table_layer(
        &self,
        writer: EntityId,
        editor: WeakEntity<EditorState>,
        owner: WeakEntity<Desk>,
        lang: vault::UiLanguage,
        child: Option<AnyWindowHandle>,
        report: impl Fn(Option<String>, &mut App) + Clone + 'static,
    ) -> AnyElement {
        let weak = Rc::downgrade(&self.cache);
        canvas(
            move |bounds, w, cx| {
                let Some(cache) = weak.upgrade() else {
                    return (vec![], grips::GridPaint::default());
                };
                let Some(editor) = editor.upgrade() else {
                    return (vec![], grips::GridPaint::default());
                };
                let cache = cache.borrow();
                let surface = hover_regions::surface(
                    cache.source.light,
                    cache.media.has_task_boxes(),
                    bounds,
                    w,
                );
                cache.media.cards.hover_surface.set(surface);
                let state = editor.read(cx);
                let Some(view) = cache.last.as_ref().filter(|v| {
                    v.active.is_some()
                        && !v.tables.is_empty()
                        && ropes_are_instances(state.text(), &v.mirror)
                }) else {
                    return (vec![], grips::GridPaint::default());
                };
                let grid = grips::Grid {
                    state,
                    editor: editor.entity_id(),
                    tables: &view.tables,
                    aligned: &cache.aligned,
                    width: cache.media.width(),
                    anchor_right: cache.media.table_anchor.right(state),
                };
                let mut handles = owner
                    .read_with(cx, |desk, _| {
                        let tab = desk.link_source(writer)?;
                        Some(grid.mirror_handles(
                            &owner,
                            bounds,
                            view.light,
                            lang,
                            &tab.n.rev,
                            child,
                            report.clone(),
                        ))
                    })
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let shades = grips::grid_shades(
                    state,
                    &view.tables,
                    &cache.aligned,
                    cache.media.width(),
                    cache.media.table_anchor.right(state),
                    view.light,
                    surface,
                );
                drop(cache);
                for (handle, rect) in &mut handles {
                    handle.layout_as_root(rect.size.map(AvailableSpace::Definite), w, cx);
                    handle.prepaint_at(rect.origin, w, cx);
                }
                (handles, shades)
            },
            |bounds, (mut handles, shades), w, cx| {
                grips::paint_grid(bounds, shades, w);
                for (handle, _) in &mut handles {
                    handle.paint(w, cx);
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    pub(crate) fn queue(&self, view: &vault::View, field: &EditorState) {
        let mut cache = self.cache.borrow_mut();
        cache.media.table_anchor.queue(view, field);
        cache.initial = false;
        cache.yaml_choice = None;
        cache.waiting = Default::default();
        cache.pending = view
            .editor_folds
            .as_ref()
            .filter(|s| s.valid())
            .map(|s| (field.display_map().fold_reset(), s.clone()));
    }

    pub(crate) fn capture(
        &self,
        index: &Index,
        editor: &EditorState,
    ) -> Option<vault::EditorFolds> {
        if let Some((reset, saved)) = &self.cache.borrow().pending
            && *reset == editor.display_map().fold_reset()
        {
            return Some(saved.clone());
        }
        index.mirror_folds(editor, &self.cache.borrow().waiting)
    }

    // The writer's parsed model may already describe a later revision.
    // Read the mirror's own display map before replacing its source.
    pub(crate) fn before_reload(
        &self,
        editor: &EditorState,
        old: &str,
    ) -> Option<vault::EditorFolds> {
        let cache = self.cache.borrow();
        let display = editor.display_map();
        if let Some((reset, saved)) = &cache.pending
            && *reset == display.fold_reset()
        {
            return Some(saved.clone());
        }
        let visible = display.folded_ranges();
        let waiting = cache.waiting.current(editor);
        if !(1..=vault::EditorFolds::MAX).contains(&(visible.len() + waiting.len())) {
            return None;
        }
        let mut ranges: Vec<_> = visible
            .iter()
            .map(|r| (r.start_line, r.end_line))
            .chain(waiting.iter().copied())
            .map(|(a, b)| Some((u32::try_from(a).ok()?, u32::try_from(b).ok()?, true)))
            .collect::<Option<_>>()?;
        ranges.sort_unstable();
        ranges.dedup();
        Some(vault::EditorFolds {
            digest: vault::outline_digest(old),
            ranges,
        })
    }

    pub(crate) fn after_reload(&self, field: &EditorState, folds: Option<vault::EditorFolds>) {
        let mut cache = self.cache.borrow_mut();
        cache.waiting = Default::default();
        cache.pending = folds.map(|s| (field.display_map().fold_reset(), s));
    }

    pub(crate) fn deferred_count(&self, editor: &EditorState) -> usize {
        self.cache.borrow().waiting.current(editor).len()
    }

    pub(crate) fn preview(&self, editor: &EditorState) -> Option<bool> {
        self.cache
            .borrow()
            .last
            .as_ref()
            .filter(|r| ropes_are_instances(editor.text(), &r.mirror))
            .map(|r| r.active.is_some())
    }

    pub(crate) fn pending(&self) -> bool {
        self.cache.borrow().pending.is_some()
    }

    pub(crate) fn sync_visuals(
        &self,
        editor: &Entity<EditorState>,
        d: &Desk,
        location: live_media::PlayerHost,
        cx: &mut Context<Desk>,
    ) {
        let mut cache = self.cache.borrow_mut();
        cache.visual_owner = Some(cx.weak_entity());
        let index = Arc::downgrade(&d.v);
        let links_changed = cache.source.links.as_mut().is_some_and(|links| {
            if links.index.ptr_eq(&index) {
                return false;
            }
            links.index = index;
            true
        });
        let mut blocks = vec![];
        let mut inline = vec![];
        let mut tiles = vec![];
        let mut panels = vec![];
        let host = match location {
            live_media::PlayerHost::Pane(pane) => bases::Host::Pane(pane),
            live_media::PlayerHost::Window(_) => bases::Host::Window(editor.entity_id()),
        };
        if d.live_in_host(host)
            && let Some(view) = &cache.last
            && let Some(active) = &view.active
            && !editor.read(cx).is_composing()
            && ropes_are_instances(&view.mirror, editor.read(cx).text())
            && let Some(owner) = cache.source.model.upgrade()
            && let Some(s) = owner.borrow().as_ref()
            && view.model.ptr_eq(&Arc::downgrade(&s.code))
        {
            d.layout_note_blocks(s, active, host, &mut panels, &mut blocks, cx);
            d.layout_visuals(s, active, &mut blocks, &mut inline, &mut tiles);
        }
        blocks.sort_by_key(|b| b.header.start);
        inline.sort_by_key(|i| i.range.start);
        let changed = cache.media.replace_blocks(blocks)
            | cache.media.replace_inline(inline)
            | cache.media.replace(tiles);
        cache.media.bases.replace(panels);
        if changed || links_changed {
            cache.media.cancel_picture_press();
            cache.media.pictures.clear();
            cache.visuals_changed = true;
            cache.refresh(editor, cx);
        }
    }

    pub(crate) fn sync(&self, editor: &Entity<EditorState>, source: LinkedSource, cx: &mut App) {
        let mut cache = self.cache.borrow_mut();
        cache.source = source;
        cache.refresh(editor, cx);
    }
}

impl Cache {
    fn form(&self, editor: &EditorState) -> Option<LinkedForm> {
        let view = self.last.as_ref()?;
        if !ropes_are_instances(editor.text(), &view.mirror)
            || editor.is_composing()
            || !editor.display_map().is_folded_at(0)
            || editor.selections().iter().any(|(r, _)| r.start < 4)
        {
            return None;
        }
        Some(LinkedForm {
            media: self.media.clone(),
            height: view.height?,
        })
    }

    fn clear(&mut self, editor: &Entity<EditorState>, cx: &mut App) {
        self.matches.clear(cx);
        self.brackets.clear(cx);
        self.pressed = None;
        self.hovered_list = None;
        if let Some(old) = self.last.take() {
            self.media.replace_blocks(vec![]);
            self.media.replace_inline(vec![]);
            self.media.replace(vec![]);
            self.media.cancel_picture_press();
            self.media.pictures.clear();
            self.media.rules.borrow_mut().clear();
            self.media.panels.clear();
            self.media.callout_icons.borrow_mut().clear();
            self.media.tasks.borrow_mut().clear();
            self.media.markers.borrow_mut().clear();
            self.yaml.set(None);
            self.hidden = false;
            self.media.property_rows.set(0);
            self.aligned = RefCell::default();
            editor.update(cx, |field, cx| {
                field.set_list_indents(Arc::from([]), None, cx);
                field.set_list_spacing(Arc::from([]), px(0.), cx);
            });
            if old.active.is_some() {
                editor.update(cx, |field, cx| {
                    field.set_hidden_prefix(None, cx);
                    field.refresh_spacers(cx);
                    field.set_projected_elements(vec![], cx);
                    field.set_preview_blocks(vec![], cx);
                    field.set_projected_widths(vec![], cx);
                });
            }
            self.layer.clear(cx);
        }
    }

    fn refresh(&mut self, editor: &Entity<EditorState>, cx: &mut App) {
        let owner = self.source.model.upgrade();
        let model = owner.as_ref().map(|m| m.borrow());
        let Some(s) = model.as_deref().and_then(Option::as_ref) else {
            self.clear(editor, cx);
            return;
        };
        let state = editor.read(cx);
        let text = state.text();
        // Mirrors have their own rope. Compare its contents once per pair of
        // snapshots, then use identity to handle scrolling and palette changes.
        let previous = self.last.as_ref().filter(|last| {
            last.model.ptr_eq(&Arc::downgrade(&s.code)) && ropes_are_instances(text, &last.mirror)
        });
        if previous.is_none() {
            self.pressed = None;
            self.hovered_list = None;
        }
        if previous.is_none() && text != &s.source {
            self.clear(editor, cx);
            return;
        }
        let Some(writer) = self.source.writer.upgrade() else {
            self.clear(editor, cx);
            return;
        };
        let original = writer.read(cx);
        if original.is_composing() || !ropes_are_instances(original.text(), &s.source) {
            self.clear(editor, cx);
            return;
        }
        let spelling = original.shared_spelling();
        let sync_spelling = match (&spelling, state.checked_spelling()) {
            (Some((_, common)), Some(local)) => !Rc::ptr_eq(common, &local),
            (None, None) => false,
            _ => true,
        };
        // Share the legal ranges, never the writer's fold choices. Reapply
        // after asynchronous syntax updates, even when styles are cached.
        let versions = (
            original.display_map().candidate_revision(),
            state.display_map().candidate_revision(),
        );
        let resync = previous.is_none() || self.candidates != Some(versions);
        // Wait for the Markdown pass to repair any transient syntax ranges.
        let ready = (!resync && self.pending.is_none()) || !s.missing_ranges(original);
        let changed = resync && ready && original.fold_candidates() != state.fold_candidates();
        let candidates = changed.then(|| original.fold_candidates().to_vec());
        let reset = state.display_map().fold_reset();
        let restore = if self.pending.is_some() && ready {
            self.pending
                .take()
                .filter(|(version, saved)| *version == reset && saved.digest == s.digest)
                .map(|(_, saved)| saved)
        } else {
            None
        };
        let retry = self.waiting.needs_sync(state);
        let yaml = s.properties_label.as_ref().and_then(|_| s.yaml_end());
        let hidden = s.properties_label.as_deref() == Some("");
        let update_prefix =
            ready && (self.yaml.get() != yaml || hidden != self.hidden || previous.is_none());
        let default_fold = ready
            && yaml.is_some()
            && self.yaml_choice.is_none()
            && restore.is_none()
            && self.pending.is_none();
        let init = ready && self.initial && self.pending.is_none();
        if init {
            self.initial = false;
        }
        if update_prefix {
            if self.hidden != hidden {
                self.media.property_collapsed.set(false);
            }
            self.yaml.set(yaml);
            self.hidden = hidden;
        }
        let reveal = yaml.is_some()
            && state.display_map().is_folded_at(0)
            && state.selections().iter().any(|(r, _)| r.start < 4);
        if sync_spelling
            || changed
            || restore.is_some()
            || (ready && retry)
            || update_prefix
            || reveal
            || init
            || default_fold
        {
            editor.update(cx, |field, cx| {
                if sync_spelling {
                    if let Some((checker, ranges)) = spelling {
                        field.install_spelling(checker, ranges, cx);
                    } else {
                        field.set_spell_checker(None, cx);
                    }
                }
                if let Some(candidates) = candidates {
                    let retained: Vec<_> = field
                        .display_map()
                        .folded_ranges()
                        .iter()
                        .filter_map(|r| {
                            candidates
                                .binary_search_by_key(&r.start_line, |f| f.start_line)
                                .ok()
                                .filter(|&i| candidates[i] == *r)
                                .map(|_| r.start_line)
                        })
                        .collect();
                    let stale = retained.len() != field.display_map().folded_ranges().len();
                    field.apply_highlighter_fold_candidates(candidates, cx);
                    if stale && restore.is_none() {
                        field.update_known_folds(retained, cx);
                    }
                }
                if update_prefix {
                    let prefix = yaml
                        .filter(|_| hidden)
                        .map(|end| gpui_component::input::FoldRange::new(0, end));
                    field.set_hidden_prefix(prefix, cx);
                }
                if let Some(saved) = restore {
                    self.waiting.restore_mirror(s, &saved, field, cx);
                } else if ready {
                    self.waiting.apply(field, cx);
                    if init
                        && let Some(end) = yaml
                        && field.selections().len() == 1
                        && field.selected_range() == (0..0)
                    {
                        let body = field.text().line_to_byte_idx(end, LineType::LF);
                        field.set_selected_range(body..body, cx);
                        field.set_folded(0, true, cx);
                        field.set_scroll_y_f64(0., cx);
                    } else if default_fold
                        && let Some(end) = yaml
                        && field.selections().iter().all(|(r, _)| {
                            r.start >= field.text().line_to_byte_idx(end, LineType::LF)
                        })
                    {
                        field.set_folded(0, true, cx);
                    } else if reveal {
                        field.set_folded(0, false, cx);
                    }
                }
            });
        }
        self.matches.refresh(editor, self.source.light, cx);
        self.brackets.refresh(s, editor, self.source.light, cx);
        let state = editor.read(cx);
        if ready {
            self.yaml_choice = yaml.map(|_| state.display_map().is_folded_at(0));
            self.candidates = Some((versions.0, state.display_map().candidate_revision()));
        }
        let text = state.text();
        let window = if text.len() < 64 * 1024 {
            0..text.len()
        } else {
            nearby_lines(
                text,
                state.visible_row_range(),
                previous.map_or(&(0..0), |r| &r.window),
            )
        };
        let active = s.projected.then(|| {
            state
                .selections()
                .into_iter()
                .map(|(r, _)| lines(text, r))
                .collect::<Vec<_>>()
        });
        if previous.is_some_and(|r| {
            r.active != active
                || r.window != window
                || r.folded != state.display_map().folded_ranges()
        }) {
            self.pressed = None;
            self.hovered_list = None;
        }
        let table_selection = active
            .as_ref()
            .filter(|a| a.len() == 1 && !s.tables.is_empty() && !state.is_composing())
            .map(|_| state.selected_range())
            .filter(|r| !r.is_empty());
        let folded = if s.projected {
            state.display_map().folded_ranges()
        } else {
            &[]
        };
        let height = yaml
            .filter(|_| {
                !hidden
                    && s.projected
                    && state.display_map().is_folded_at(0)
                    && active
                        .as_ref()
                        .is_some_and(|ranges| !ranges.iter().any(|r| r.contains(&0)))
            })
            .map(|end| (end * 3 / 2).clamp(4, 10));
        let open = height.is_some() && !self.media.property_collapsed.get();
        let rows = if open { height.unwrap_or_default() } else { 0 };
        let mut resized = self.media.property_rows.replace(rows) != rows;
        resized |= std::mem::take(&mut self.visuals_changed);
        let mut notify_visuals = None;
        if previous.is_none_or(|v| v.active != active) {
            // A popout can update its local projection without rendering Desk.
            // Rebuild media even when the note has no nested Markdown cards.
            if (!s.media.pictures.is_empty()
                || !s.media.figures.is_empty()
                || !s.media.standalone.is_empty()
                || !s.media.queries.is_empty()
                || !s.media.bases.is_empty())
                && let Some(owner) = self.visual_owner.as_ref().and_then(|owner| owner.upgrade())
            {
                notify_visuals = Some(owner.entity_id());
            }
            resized |= self.media.replace_blocks(vec![])
                | self.media.replace_inline(vec![])
                | self.media.replace(vec![]);
            self.media.cancel_picture_press();
            self.media.pictures.clear();
        }
        let light = self.source.light;
        let version = colors::version();
        let font_generation = crate::fonts::generation();
        if previous.is_some_and(|r| {
            r.window == window
                && r.links == self.source.links
                && r.light == light
                && r.version == version
                && r.font_generation == font_generation
                && r.em == self.source.em
                && r.ready == s.code_ready
                && r.active == active
                && r.hovered_list == self.hovered_list
                && r.table_selection == table_selection
                && r.folded == folded
                && r.open == open
                && r.height == height
                && !resized
        }) {
            return;
        }
        if previous.is_none() {
            self.aligned = RefCell::new(s.aligned.borrow().for_mirror());
        }
        let mut styles = markdown_styles(
            &s.spans,
            &window,
            active.as_deref(),
            light,
            f32::from(self.source.em),
            self.source.links.as_ref(),
        );
        let mut parts = vec![];
        let mut titles = vec![];
        if let Some(active) = &active {
            let outside =
                |r: &Range<usize>| !active.iter().any(|a| a.start < r.end && r.start < a.end);
            let start = s.parts.partition_point(|(p, _)| p.end <= window.start);
            // Project the YAML header from this view's own fold and form state.
            if height.is_some() && window.start == 0 {
                parts.push((0..1, Some(if open { '▾' } else { '▸' })));
                parts.push((1..3, Some('⚙')));
            }
            // Never inherit a callout's direction from the writer.
            for (r, glyph) in s.parts[start..]
                .iter()
                .take_while(|(p, _)| p.start < window.end)
            {
                if !outside(r) || (s.properties_label.is_some() && r.start < 3) {
                    continue;
                }
                let glyph = if matches!(glyph, Some('▾' | '▸')) {
                    let row = text.byte_to_line_idx(r.start, LineType::LF);
                    Some(if state.display_map().is_folded_at(row) {
                        '▸'
                    } else {
                        '▾'
                    })
                } else {
                    *glyph
                };
                parts.push((r.clone(), glyph));
            }
            for (span, row) in &s.setext {
                if outside(span) {
                    titles.push(gpui_component::input::FoldRange::new(row - 1, row + 1));
                }
            }
            s.style_mirror_lists(&mut styles, state, light, self.hovered_list);
            s.style_table_cells(&mut styles, &window, table_selection.as_ref(), light);
        }
        styles.extend(syntax::editor::decorations(
            &s.code,
            &window,
            light,
            s.code_ready,
        ));
        let blocks = self.media.blocks.borrow();
        let inline = self.media.inline.borrow();
        parts.retain(|(r, _)| {
            inline
                .get(inline.partition_point(|i| i.range.end <= r.start))
                .is_none_or(|i| i.range.start >= r.end)
                && blocks
                    .get(blocks.partition_point(|b| b.header.end <= r.start))
                    .is_none_or(|b| b.header.start >= r.end)
        });
        titles.extend(
            blocks
                .iter()
                .filter(|b| b.first < b.last)
                .map(|b| gpui_component::input::FoldRange::new(b.first, b.last + 1)),
        );
        titles.sort_by_key(|r| r.start_line);
        let widths = inline
            .iter()
            .map(|i| (i.range.clone(), i.advance))
            .chain(blocks.iter().map(|b| (b.header.clone(), px(4.))))
            .collect();
        drop(blocks);
        drop(inline);
        s.update_rules(&self.media, &parts, light);
        self.media.panels.set(&s.panels, text, light);
        s.style_task_labels(&self.media, &mut styles, light);
        self.last = Some(Rendered {
            links: self.source.links.clone(),
            hovered_list: self.hovered_list,
            tables: s.tables.clone(),
            label: s.properties_label.clone(),
            height,
            open,
            model: Arc::downgrade(&s.code),
            mirror: text.clone(),
            window,
            light,
            version,
            font_generation,
            em: self.source.em,
            ready: s.code_ready,
            active,
            table_selection,
            folded: folded.to_vec(),
            parts,
        });
        if let Some(id) = notify_visuals {
            cx.notify(id);
        }
        let measured = self
            .last
            .as_ref()
            .unwrap()
            .parts
            .iter()
            .map(|(r, glyph)| (r.clone(), glyph.map(projection::measure_as)))
            .collect();
        editor.update(cx, |field, cx| {
            if resized {
                field.refresh_spacers(cx);
            }
            let rendered = self.last.as_ref().unwrap();
            let style = colors::tasks(light);
            let em = self.source.em as f32;
            field.set_list_indents(
                s.indents.clone(),
                style.editor_step(s.projected, em).map(px),
                cx,
            );
            field.set_list_spacing(
                s.list_rows.clone(),
                px(reading::lists::spacing(style, em)),
                cx,
            );
            s.install_elements(
                &self.media,
                measured,
                &rendered.window,
                rendered.active.as_deref(),
                light,
                self.source.em,
                field,
                cx,
            );
            field.set_preview_blocks(titles, cx);
            field.set_projected_widths(widths, cx);
        });
        self.layer.set(styles, cx);
    }
}
