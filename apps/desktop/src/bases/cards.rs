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
        let Presentation::Cards {
            width: preferred, ..
        } = table.presentation
        else {
            return (grid, None);
        };
        let scroll = self.scroll.clone();
        let (columns, width) = fit(f32::from(scroll.bounds().size.width), preferred);
        let layout = self.cards.clone();
        let targets = self.page_targets(table, self.offset);
        let found = self.found.as_ref().and_then(|path| {
            targets
                .iter()
                .position(|row| row.is_some_and(|i| &table.rows[i].path == path))
        });
        let desk = cx.weak_entity();
        let grid = grid
            .flex()
            .flex_wrap()
            .content_start()
            .items_start()
            .gap(px(GAP))
            .on_children_prepainted(move |_, w, cx| {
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
                let resize = fit(f32::from(bounds.size.width), preferred) != (columns, width);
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
        (grid, Some(width))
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
            if !self.folds.hidden(table, i)
                && let Some(Cover::Image(path)) = &table.rows[i].cover
                && !paths.contains(path)
            {
                paths.push(path.clone());
                if paths.len() == 32 {
                    break;
                }
            }
        }
        let missing = layout.visible.iter().any(|&i| {
            matches!(&table.rows[i].cover, Some(Cover::Image(path))
                if paths.contains(path) && !self.images.contains(path))
        });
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
    pub(super) fn cover_button(
        &self,
        view: &View,
        at: Option<(Host, usize)>,
        index: usize,
        row: &str,
        image: &str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let generation = Arc::downgrade(&view.generation);
        let row = row.to_owned();
        let image = image.to_owned();
        let label = self
            .appearance
            .language
            .text("Увеличить обложку", "Enlarge cover");
        self.base_icon(div().id(("base-cover", index)), Icon::ExpandPreview, label)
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
        if !matches!(table.presentation, Presentation::Cards { .. })
            || !(view.offset..view.offset + PAGE).contains(&index)
            || !table.rows.get(index).is_some_and(|r| {
                r.path == row && matches!(&r.cover,Some(Cover::Image(path)) if path==image)
            })
            || view.folds.hidden(table, index)
            || doc
                .file_revision()
                .is_some_and(|rev| self.v.base_changed(&view.path, rev))
        {
            return Err("Refresh the Base and reveal the exact card first");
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
                                }) || d.linked_block_host(Host::Window(id), cx).is_some_and(|(t, field)| {
                                    d.window_blocks.get(&id).is_some_and(|v| v.window == w.window_handle())
                                        && t.visible_base_defs_for(usize::MAX, Some(&field), cx)
                                            .is_ok_and(|defs| defs.contains_key(&block))
                                }))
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
