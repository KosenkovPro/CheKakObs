use super::*;
use std::cell::RefCell;
use std::rc::Rc;
use vault::bases::Table;

const GAP: f32 = 12.0;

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
    pending: bool,
    columns: usize,
    width: f32,
    visible: Vec<usize>,
    anchor: Option<(usize, Pixels, Pixels)>,
}
pub(super) type Shared = Rc<RefCell<Layout>>;

const THUMBNAILS: usize = 4;

pub(super) fn queue_images(row: &vault::bases::Row, paths: &mut Vec<String>) {
    let cover = match &row.cover {
        Some(Cover::Image(p)) => Some(p),
        _ => None,
    };
    for p in cover.into_iter().chain(
        row.image_cells
            .values()
            .flat_map(|v| v.iter().take(THUMBNAILS)),
    ) {
        if paths.len() >= 32 {
            break;
        }
        if !paths.contains(p) {
            paths.push(p.clone());
        }
    }
}

impl View {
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
    ) -> (Div, Option<f32>) {
        let is_table = table.presentation == Presentation::Table;
        let preferred = match table.presentation {
            Presentation::Cards { width, .. } => Some(width),
            _ => None,
        };
        let rendered_x = self.scroll.offset().x;
        let revealing = self.revealing_row.clone();
        let font = self.table_font.clone();
        let scroll = self.scroll.clone();
        let (columns, width) = preferred
            .map(|p| fit(f32::from(scroll.bounds().size.width), p))
            .unwrap_or_default();
        let layout = self.cards.clone();
        let targets = self.page_targets(table, self.offset);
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
            .when(preferred.is_some(), |g| {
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
                // Keep a visible search result or the first visible card in
                // place across reflow. Never undo wheel or explicit navigation.
                if (state.width != width || state.columns != columns)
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
                let resize = preferred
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
        (grid, preferred.map(|_| width))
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
                queue_images(&table.rows[i], &mut paths);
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

pub(super) fn describe_cover(row: &vault::bases::Row) -> serde_json::Value {
    use serde_json::json;
    match &row.cover {
        Some(Cover::Image(path)) => json!({"kind":"image","path":path}),
        Some(Cover::Color(color)) => json!({"kind":"color","color":format!("#{color:06x}")}),
        Some(Cover::Unavailable) => json!({"kind":"unavailable"}),
        None => serde_json::Value::Null,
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
        for (n, path) in images.iter().take(THUMBNAILS).enumerate() {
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
            if let Some((data, _)) = self.pictures.board_image(path) {
                tile = tile.child(img(data).size_full().object_fit(ObjectFit::Contain));
            } else {
                tile = tile.child(
                    div()
                        .text_xs()
                        .truncate()
                        .child(self.pictures.board_error(path).unwrap_or(path).to_owned()),
                );
            }
            if view.selection.is_none() {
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
            strip = strip.child(
                div()
                    .text_sm()
                    .child(format!("+{}", images.len() - THUMBNAILS)),
            );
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
        let label = self
            .appearance
            .language
            .text("Увеличить изображение", "Enlarge image");
        let button = match cell {
            None => div().id(("base-cover", index)),
            Some((column, n)) => div().id(SharedString::from(format!(
                "base-image-{index}-{column}-{n}"
            ))),
        };
        self.base_icon(button, Icon::ExpandPreview, label)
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
            || self.v.local_media(image) != Some(vault::LocalMedia::Picture)
        {
            return Err("Finish the current interaction and choose a local image");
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
                    && (matches!(&r.cover,Some(Cover::Image(path)) if path==image)
                        || r.image_cells.values().flatten().any(|path| path == image))
            })
            || view.folds.hidden(table, index)
            || doc
                .file_revision()
                .is_some_and(|rev| self.v.base_changed(&view.path, rev))
        {
            return Err("Refresh the Base and reveal the exact row first");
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
