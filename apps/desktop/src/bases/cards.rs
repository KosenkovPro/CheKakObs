use super::*;
use std::cell::RefCell;
use std::rc::Rc;
use vault::bases::Table;

const GAP: f32 = 12.0;

#[derive(Clone, Default)]
pub(super) struct BoardLayout {
    // Flat indices are shared with page_targets. Each column reports the
    // screen bounds of its children after the outer scroll has been applied.
    items: Rc<RefCell<Vec<Option<Bounds<Pixels>>>>>,
    columns: Rc<std::cell::Cell<usize>>,
}

pub(super) struct Flow {
    outer: Stateful<Div>,
    lane: Vec<AnyElement>,
    footer: Option<AnyElement>,
    start: usize,
    board: Option<(BoardLayout, f32)>,
}
impl Flow {
    pub(super) fn new(outer: Stateful<Div>, board: Option<(BoardLayout, f32)>) -> Self {
        Self {
            outer,
            board,
            start: 0,
            lane: Vec::new(),
            footer: None,
        }
    }

    pub(super) fn child(mut self, element: impl IntoElement) -> Self {
        if self.board.is_some() {
            self.lane.push(element.into_any_element());
        } else {
            self.outer = self.outer.child(element);
        }
        self
    }

    // A creation button belongs to the lane, but has no corresponding
    // row in page_targets. Keep it outside the indexed children.
    pub(super) fn with_footer(mut self, button: impl IntoElement) -> Self {
        self.footer = Some(button.into_any_element());
        self
    }

    pub(super) fn next(mut self) -> Self {
        let Some((layout, width)) = &self.board else {
            return self;
        };
        if self.lane.is_empty() {
            return self;
        }
        let start = self.start;
        let indexed = self.lane.len();
        self.start += indexed;
        let bounds = layout.items.clone();
        layout.columns.set(layout.columns.get() + 1);
        let lane = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(*width))
            .gap_2()
            .children(std::mem::take(&mut self.lane))
            .children(self.footer.take())
            .on_children_prepainted(move |children, _, _| {
                let mut slots = bounds.borrow_mut();
                for (i, rect) in children.iter().take(indexed).enumerate() {
                    if let Some(slot) = slots.get_mut(start + i) {
                        *slot = Some(*rect);
                    }
                }
            });
        self.outer = self.outer.child(lane);
        self
    }

    pub(super) fn empty(self, strip: AnyElement, count: usize) -> Self {
        let mut flow = self.next();
        if let Some((layout, width)) = &flow.board {
            let lanes = if count > 128 { 1 } else { count };
            layout.columns.set(layout.columns.get() + lanes);
            flow.start += 1;
            let size = lanes as f32 * (*width + GAP) - GAP;
            flow.outer = flow.outer.child(div().flex_none().w(px(size)).child(strip));
        } else {
            flow.outer = flow.outer.child(strip);
        }
        flow
    }

    pub(super) fn finish(self) -> Stateful<Div> {
        self.next().outer
    }
}

// cardSize is the preferred width. Fit whole columns, distributing spare
// space equally, including on the final, partly populated line.
fn fit(width: f32, preferred: f32) -> (usize, f32) {
    if width <= 0. {
        return (1, preferred);
    }
    let columns = ((width + GAP) / (preferred + GAP)).round().max(1.) as usize;
    let size = (width - GAP * (columns - 1) as f32) / columns as f32;
    (columns, (size * 64.).floor().max(1.) / 64.)
}

#[derive(Default)]
pub(super) struct Layout {
    pub(super) galleries: std::collections::BTreeMap<(usize, usize), usize>,
    pending: bool,
    columns: usize,
    width: f32,
    visible: Vec<usize>,
    anchor: Option<(usize, Pixels, Pixels)>,
}
pub(super) type Shared = Rc<RefCell<Layout>>;

pub(super) const THUMBNAILS: usize = 4;

pub(super) fn queue_images(
    row: &vault::bases::Row,
    index: usize,
    layout: &Layout,
    paths: &mut Vec<String>,
) {
    let cover = match &row.cover {
        Some(Cover::Image(p)) => Some(p),
        _ => None,
    };
    for p in cover
        .into_iter()
        .chain(row.image_cells.iter().flat_map(|(&column, v)| {
            let start = layout
                .galleries
                .get(&(index, column))
                .copied()
                .unwrap_or_default();
            v.iter().skip(start).take(THUMBNAILS)
        }))
    {
        if paths.len() >= 32 {
            break;
        }
        if !remote_image(p) && !paths.contains(p) {
            paths.push(p.clone());
        }
    }
}

impl View {
    pub(super) fn image_start(&self, index: usize, column: usize) -> usize {
        self.cards
            .borrow()
            .galleries
            .get(&(index, column))
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn page_images(
        &mut self,
        index: usize,
        path: &str,
        column: usize,
        start: usize,
    ) -> Result<(), &'static str> {
        if !self.mcp_idle()
            || self.source
            || self.selection.is_some()
            || self.row_writes.pending()
            || !(self.offset..self.offset + PAGE).contains(&index)
            || !start.is_multiple_of(THUMBNAILS)
        {
            return Err("Reveal the gallery row and choose a page boundary");
        }
        let table = self
            .data
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
            .ok_or("Refresh the Base")?;
        let images = table
            .rows
            .get(index)
            .filter(|r| r.path == path && !self.folds.hidden(table, index))
            .and_then(|r| r.image_cells.get(&column))
            .filter(|v| start < v.len())
            .ok_or("Gallery unavailable or page out of range")?;
        let mut layout = self.cards.borrow_mut();
        if start == 0 {
            layout.galleries.remove(&(index, column));
        } else {
            layout.galleries.insert((index, column), start);
        }
        let mut paths = Vec::new();
        for p in images
            .iter()
            .skip(start)
            .take(THUMBNAILS)
            .chain(self.images.iter())
        {
            if !remote_image(p) && !paths.contains(p) {
                paths.push(p.clone());
            }
            if paths.len() == 32 {
                break;
            }
        }
        self.images = Arc::new(paths);
        Ok(())
    }

    pub(crate) fn accepts_cover_return(&self, path: &str) -> bool {
        self.path == path && self.mcp_idle() && !self.interrupted_range
    }

    pub(super) fn card_metrics(&self) -> Option<serde_json::Value> {
        let layout = self.cards.borrow();
        if self.source
            || layout.pending
            || layout.columns == 0
            || self.edit.is_some()
            || self.summary.is_some()
        {
            return None;
        }
        Some(
            serde_json::json!({"columns":layout.columns,"width":layout.width,"visibleRows":layout.visible}),
        )
    }

    pub(super) fn card_grid(
        &self,
        grid: Div,
        table: &Table,
        cx: &Context<Desk>,
    ) -> (Div, Option<f32>, Option<(BoardLayout, f32)>) {
        let is_table = table.presentation == Presentation::Table;
        let preferred = match table.presentation {
            Presentation::Cards { width, .. } => Some(width),
            _ => None,
        };
        let rendered_x = self.scroll.offset().x;
        let revealing = self.revealing_row.clone();
        let font = self.table_font.clone();
        let scroll = self.scroll.clone();
        let kanban = table.kanban;
        let (columns, width) = preferred
            .map(|p| {
                if kanban {
                    (1, p)
                } else {
                    fit(f32::from(scroll.bounds().size.width), p)
                }
            })
            .unwrap_or_default();
        let layout = self.cards.clone();
        let targets = self.page_targets(table, self.offset);
        let board = kanban.then(|| BoardLayout {
            items: Rc::new(RefCell::new(vec![None; targets.len()])),
            ..Default::default()
        });
        let measured = board.clone();
        let found = self.found.as_ref().and_then(|path| {
            targets
                .iter()
                .position(|row| row.is_some_and(|i| &table.rows[i].path == path))
        });
        let desk = cx.weak_entity();
        let track = preferred.is_some()
            || targets
                .iter()
                .flatten()
                .any(|&i| !table.rows[i].image_cells.is_empty());
        let grid = grid
            .when(kanban, |g| g.flex().flex_row().items_start().gap(px(GAP)))
            .when(!kanban && preferred.is_some(), |g| {
                g.flex()
                    .flex_wrap()
                    .content_start()
                    .items_start()
                    .gap(px(GAP))
            })
            .on_children_prepainted(move |_, w, cx| {
                if is_table {
                    font.replace(Some((w.text_style(), w.rem_size())));
                    // GPUI aligns oversized items on both axes. A row jump
                    // should only move vertically, even on a very wide table.
                    if revealing.replace(false) {
                        let pos = scroll.offset();
                        let x = rendered_x.clamp(-scroll.max_offset().x, px(0.));
                        if pos.x != x {
                            scroll.set_offset(point(x, pos.y));
                            w.request_animation_frame();
                        }
                    }
                    // Cell reveal and viewport changes can adjust the scroll
                    // offset during prepaint, after the header was laid out.
                    if scroll.offset().x != rendered_x {
                        w.request_animation_frame();
                    }
                }
                if !track {
                    return;
                }
                let bounds = scroll.bounds();
                if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
                    return;
                }
                let mut state = layout.borrow_mut();
                let offset = scroll.offset();
                let mut y = offset.y;
                let columns = measured.as_ref().map_or(columns, |b| b.columns.get());
                if let Some(board) = &measured
                    && revealing.replace(false)
                    && let Some(i) = found
                    && let Some(rect) = board.items.borrow()[i]
                {
                    let delta = |a: Pixels, b: Pixels, c: Pixels, d: Pixels| {
                        if a < c || b - a > d - c {
                            c - a
                        } else if b > d {
                            d - b
                        } else {
                            px(0.)
                        }
                    };
                    let shift = point(
                        delta(rect.left(), rect.right(), bounds.left(), bounds.right()),
                        delta(rect.top(), rect.bottom(), bounds.top(), bounds.bottom()),
                    );
                    if shift.x != px(0.) || shift.y != px(0.) {
                        scroll.set_offset(offset + shift);
                        w.request_animation_frame();
                    }
                }
                // Keep a visible search result or the first visible card in
                // place across reflow. Never undo wheel or explicit navigation.
                if !kanban
                    && (state.width != width || state.columns != columns)
                    && let Some((child, relative, previous)) = state.anchor
                    && previous.clamp(-scroll.max_offset().y, px(0.)) == y
                    && !cx.has_active_drag()
                    && let Some(item) = scroll.bounds_for_item(child)
                {
                    let target = (bounds.top() + relative - item.top())
                        .clamp(-scroll.max_offset().y, px(0.));
                    if (y - target).abs() > px(0.5) {
                        y = target;
                        scroll.set_offset(point(offset.x, y));
                        w.request_animation_frame();
                    }
                }
                let mut visible = Vec::new();
                let mut anchor = None;
                for (child, index) in targets.iter().enumerate() {
                    let Some(index) = *index else { continue };
                    if let Some(board) = &measured {
                        if let Some(rect) = board.items.borrow()[child]
                            && rect.intersects(&bounds)
                        {
                            visible.push(index);
                        }
                        continue;
                    }
                    let Some(item) = scroll.bounds_for_item(child) else {
                        continue;
                    };
                    if item.bottom() + y <= bounds.top() || item.top() + y >= bounds.bottom() {
                        continue;
                    }
                    if anchor.is_none() || Some(child) == found {
                        anchor = Some((child, item.top() + y - bounds.top(), y));
                    }
                    visible.push(index);
                }
                let changed = state.visible != visible;
                state.visible = visible;
                let resize = !kanban
                    && preferred
                        .is_some_and(|p| fit(f32::from(bounds.size.width), p) != (columns, width));
                // The first frame after a resize still uses the previous
                // width. Do not lose the old anchor to this temporary wrap.
                if !resize || state.anchor.is_none() {
                    state.anchor = anchor;
                }
                state.pending = resize;
                state.width = width;
                state.columns = columns;
                if resize || changed {
                    let layout = layout.clone();
                    let desk = desk.clone();
                    w.on_next_frame(move |w, cx| {
                        let _ = desk.update(cx, |desk, cx| {
                            let Some((view, _)) = desk
                                .watched_bases(true)
                                .find(|(view, _)| Rc::ptr_eq(&view.cards, &layout))
                            else {
                                return;
                            };
                            let queued = view.prioritize_covers();
                            if resize || queued {
                                cx.notify();
                                w.refresh();
                            }
                        });
                    });
                }
            });
        (grid, preferred.map(|_| width), board.map(|b| (b, width)))
    }

    fn prioritize_covers(&mut self) -> bool {
        let Some(Ok(doc)) = &self.data else {
            return false;
        };
        let Ok(table) = &doc.table else { return false };
        let layout = self.cards.borrow();
        let Some(&first) = layout.visible.first() else {
            return false;
        };
        let end = (self.offset + PAGE).min(table.rows.len());
        let mut paths = Vec::new();
        // Keep a buffer on each side so small scrolls reuse the same queue.
        let start = first.saturating_sub(8).max(self.offset);
        let focused = layout
            .visible
            .iter()
            .copied()
            .find(|&i| self.found.as_ref() == Some(&table.rows[i].path));
        for i in focused
            .into_iter()
            .chain(layout.visible.iter().copied())
            .chain(start..end)
            .chain((self.offset..start).rev())
        {
            if !self.folds.hidden(table, i) {
                queue_images(&table.rows[i], i, &layout, &mut paths);
                if paths.len() == 32 {
                    break;
                }
            }
        }
        let missing = paths.iter().any(|path| !self.images.contains(path));
        // Other panes share the image budget. Move the current region up
        // even on short pages where all paths fit in this panel's queue.
        let near = paths
            .first()
            .is_none_or(|first| self.images.iter().take(8).any(|p| p == first));
        if !missing && near {
            return false;
        }
        self.images = Arc::new(paths);
        true
    }
}

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn formula_images(
        &self,
        view: &View,
        at: Option<(Host, usize)>,
        index: usize,
        column: usize,
        row: &vault::bases::Row,
        images: &[String],
        cx: &Context<Self>,
    ) -> Div {
        let mut strip = div().flex().flex_wrap().gap_1().max_w_full().items_center();
        let start = view.image_start(index, column);
        let pager = |to: usize, label: &'static str| {
            let generation = Arc::downgrade(&view.generation);
            let path = row.path.clone();
            let hover = self.chrome_hover();
            div()
                .id(SharedString::from(format!("gallery-{index}-{column}-{to}")))
                .role(Role::Button)
                .aria_label(if to < start {
                    self.appearance
                        .language
                        .text("Предыдущие изображения", "Previous images")
                } else {
                    self.appearance
                        .language
                        .text("Следующие изображения", "Next images")
                })
                .cursor_pointer()
                .px_1()
                .rounded_md()
                .text_color(self.accent())
                .hover(move |d| d.bg(hover))
                .child(label)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |desk, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(view) = desk.panel_mut(at, &generation)
                        && view.image_start(index, column) == start
                        && view.page_images(index, &path, column, to).is_ok()
                    {
                        cx.notify();
                    }
                }))
        };
        if start > 0 && view.selection.is_none() {
            strip = strip.child(pager(start - THUMBNAILS, "‹"));
        }
        for (n, path) in images.iter().enumerate().skip(start).take(THUMBNAILS) {
            let mut tile = div()
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .bg(self.selected())
                .rounded_md()
                .overflow_hidden()
                .max_w_full()
                .w(px(if images.len() == 1 { 108. } else { 64. }))
                .h(px(64.));
            let remote = remote_image(path);
            if remote {
                tile = self.remote_image_tile(tile, path);
            } else if let Some((data, _)) = self.pictures.board_image(path) {
                tile = tile.child(img(data).size_full().object_fit(ObjectFit::Contain));
            } else {
                tile = tile.child(
                    div()
                        .text_xs()
                        .truncate()
                        .child(self.pictures.board_error(path).unwrap_or(path).to_owned()),
                );
            }
            if view.selection.is_none() && (!remote || self.can_load_image(path)) {
                tile = tile.child(self.cover_button(
                    view,
                    at,
                    index,
                    &row.path,
                    path,
                    Some((column, n)),
                    cx,
                ));
            }
            strip = strip.child(tile);
        }
        if images.len() > THUMBNAILS {
            let end = (start + THUMBNAILS).min(images.len());
            strip = strip.child(div().text_xs().child(format!(
                "{}–{} / {}",
                start + 1,
                end,
                images.len()
            )));
            if end < images.len() && view.selection.is_none() {
                strip = strip.child(pager(end, "›"));
            }
        }
        strip
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn cover_button(
        &self,
        view: &View,
        at: Option<(Host, usize)>,
        index: usize,
        row: &str,
        image: &str,
        cell: Option<(usize, usize)>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let generation = Arc::downgrade(&view.generation);
        let row = row.to_owned();
        let image = image.to_owned();
        let lang = self.appearance.language;
        let (icon, label) = if remote_image(&image) {
            (
                Icon::Globe,
                lang.text("Загрузить внешнее изображение", "Load remote image"),
            )
        } else {
            (
                Icon::ExpandPreview,
                lang.text("Увеличить изображение", "Enlarge image"),
            )
        };
        let button = match cell {
            None => div().id(("base-cover", index)),
            Some((column, n)) => div().id(SharedString::from(format!(
                "base-image-{index}-{column}-{n}"
            ))),
        };
        self.base_icon(button, icon, label)
            .absolute()
            .top_1()
            .right_1()
            .bg(self.panel().opacity(0.9))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |desk, _, w, cx| {
                cx.stop_propagation();
                let _ = desk.open_card_cover(at, &generation, index, &row, &image, w, cx);
            }))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn open_card_cover(
        &mut self,
        at: Option<(Host, usize)>,
        generation: &std::sync::Weak<()>,
        index: usize,
        row: &str,
        image: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.workspace.bases
            || self.zoom.is_some()
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
        {
            return Err("Finish the current interaction before opening a cover");
        }
        let view = match at {
            Some((host, block)) => self.range_blocks(host).and_then(|b| b.get(block)),
            None => self.base.as_ref(),
        }
        .filter(|v| generation.ptr_eq(&Arc::downgrade(&v.generation)) && v.mcp_idle() && !v.source)
        .ok_or("Base changed or busy")?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Base unavailable")?;
        let table = doc.table.as_ref().map_err(|_| "Cards unavailable")?;
        if !(view.offset..view.offset + PAGE).contains(&index)
            || !table.rows.get(index).is_some_and(|r| {
                r.path == row
                    && (matches!(&r.cover,Some(Cover::Image(path) | Cover::Remote(path)) if path==image)
                        || r.image_cells.values().flatten().any(|path| path == image))
            })
            || view.folds.hidden(table, index)
            || doc
                .file_revision()
                .is_some_and(|rev| self.v.base_changed(&view.path, rev))
        {
            return Err("Refresh the Base and reveal the exact row first");
        }
        if remote_image(image) {
            return self.request_remote_cover(image, cx);
        }
        if self.v.local_media(image) != Some(vault::LocalMedia::Picture) {
            return Err("Choose a local image");
        }
        let path = image.to_owned();
        match at {
            Some((Host::Window(id), block)) => {
                let host = self
                    .window_blocks
                    .get(&id)
                    .filter(|v| v.active && v.window == w.window_handle())
                    .ok_or("Window changed")?;
                let popout = host.popout.clone();
                let snapshot = view.mcp_token(doc.file_revision().unwrap_or_default());
                let desk = cx.weak_entity();
                let generation = generation.clone();
                let vault = Arc::downgrade(&self.v);
                // The MCP handler can already hold the Popout entity. Wait
                // for it to be released, then validate the originating block.
                w.on_next_frame(move |w, cx| {
                    let valid = desk
                        .read_with(cx, |d, cx| {
                            vault.ptr_eq(&Arc::downgrade(&d.v))
                                && d.workspace.bases
                                && !d.mcp_dialog_open()
                                && !d.jump_busy(cx)
                                && (d.window_tab(w.window_handle()).is_some_and(|t| {
                                    t.e.entity_id() == id && !t.e.read(cx).is_composing()
                                }) || d.linked_block_host(Host::Window(id), cx).is_some_and(
                                    |(t, field)| {
                                        d.window_blocks
                                            .get(&id)
                                            .is_some_and(|v| v.window == w.window_handle())
                                            && t.visible_base_defs_for(usize::MAX, Some(&field), cx)
                                                .is_ok_and(|defs| defs.contains_key(&block))
                                    },
                                ))
                                && d.range_blocks(Host::Window(id))
                                    .and_then(|b| b.get(block))
                                    .is_some_and(|v| {
                                        generation.ptr_eq(&Arc::downgrade(&v.generation))
                                            && v.mcp_idle()
                                            && v.data
                                                .as_ref()
                                                .and_then(|d| d.as_ref().ok())
                                                .is_some_and(|doc| {
                                                    let revision = doc.file_revision();
                                                    v.mcp_token(revision.unwrap_or_default())
                                                        == snapshot
                                                        && revision.is_none_or(|rev| {
                                                            !d.v.base_changed(&v.path, rev)
                                                        })
                                                })
                                    })
                        })
                        .unwrap_or(false);
                    if valid {
                        let _ = popout.update(cx, |p, cx| p.open_block_picture(id, path, w, cx));
                    }
                });
            }
            Some((Host::Pane(pane), _)) => {
                if !self.focus_base_host(pane, w, cx) {
                    return Err("Pane changed");
                }
                self.show_picture(Some(path), w, cx);
            }
            None => self.show_picture(Some(path), w, cx),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{GAP, fit};

    #[test]
    fn cards_use_whole_columns_and_fit_narrow_panes() {
        assert_eq!(fit(0., 200.), (1, 200.));
        assert_eq!(fit(75., 200.), (1, 75.));
        assert_eq!(fit(624., 200.), (3, 200.));
        for w in [210.25, 490., 751.5, 1200., 1920., 3840.] {
            for preferred in [60., 200., 1200.] {
                let (columns, width) = fit(w, preferred);
                let used = columns as f32 * width + (columns - 1) as f32 * GAP;
                assert!(columns > 0 && width > 0.);
                assert!(used <= w && w - used < columns as f32 / 64.);
            }
        }
    }
}
