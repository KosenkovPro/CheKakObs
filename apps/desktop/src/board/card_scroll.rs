use super::*;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use vault::board::CardPreview;

#[derive(Default, Copy, Clone)]
pub(super) struct Position {
    y: f32,
    max: f32,
    viewport: f32,
    scale: f32,
}
pub(super) type Positions = RefCell<HashMap<String, Rc<Cell<Position>>>>;

pub(super) struct Drag {
    id: String,
    cell: std::rc::Weak<Cell<Position>>,
    origin: Pixels,
    start: Position,
    factor: f32,
}

pub(super) fn scroll_source(card: &vault::board::CardPreview) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    card.fold_source
        .unwrap_or_else(|| Sha256::digest(card.text.as_bytes()).into())
}

pub(super) fn offsets(positions: &Positions) -> HashMap<String, Position> {
    positions
        .borrow()
        .iter()
        .filter_map(|(id, cell)| {
            let position = cell.get();
            (position.y > 0.).then(|| (id.clone(), position))
        })
        .collect()
}

/// Positions in the same folded text returned by desktop_canvas previewFor.
pub(super) struct Displayed {
    pub text: String,
    pub token: String,
    documents: Value,
    starts: Vec<Option<usize>>,
    hidden_by: Vec<Option<usize>>,
    tasks: HashMap<usize, usize>,
}

impl Displayed {
    pub fn action(&self, card: &CardPreview, span: std::ops::Range<usize>) -> Value {
        if card.blocks.is_empty() {
            return json!({"block":null,"inPreview":true,"hiddenByBlock":null,
                "startByte":span.start,"endByte":span.end});
        }
        // An empty heading can own a fold even though it has no caption bytes.
        let index = card.blocks.partition_point(|b| {
            b.text.end < span.start || (!span.is_empty() && b.text.end == span.start)
        });
        let Some(block) = card
            .blocks
            .get(index)
            .filter(|b| b.text.start <= span.start && span.end <= b.text.end)
        else {
            return Value::Null;
        };
        let start = self.starts[index]
            .filter(|_| span.end - block.text.start <= block.displayed(&card.text).len())
            .map(|at| at + span.start - block.text.start);
        let mut info = json!({"block":index,"inPreview":start.is_some(),"hiddenByBlock":self.hidden_by[index],
            "startByte":start,"endByte":start.map(|at|at+span.len()),
            "quoteDepth":block.quote_depth,"listDepth":block.list_depth,
            "listNumber":match block.list_marker { Some(vault::ListMarker::Number(n)) => Some(n), _ => None },
            "bullet":matches!(block.list_marker,Some(vault::ListMarker::Bullet))});
        if let vault::board::CardStyle::Table { cells, .. } = &block.style
            && let Some(col) = cells
                .iter()
                .position(|c| c.start <= span.start && span.end <= c.end)
        {
            info["tableBlock"] = json!(index);
            info["column"] = json!(col);
        } else if let Some(owner) = card.cell_at(&span) {
            info["tableBlock"] = json!(owner.table_block);
            info["column"] = json!(owner.column);
        }
        info
    }

    fn excerpt_report(&self, card: &CardPreview) -> Vec<Value> {
        card.excerpts
            .iter()
            .map(|e| {
                let mut item = json!(e);
                if e.depth > 1 {
                    let parent = card.excerpts.iter().rev().find(|outer| {
                        outer.depth + 1 == e.depth
                            && outer.start_byte < e.start_byte
                            && e.end_byte <= outer.end_byte
                    });
                    item["parentStartByte"] = json!(parent.map(|outer| outer.start_byte));
                }
                let mut first = None;
                let mut last = None;
                let mut hidden = None;
                for (i, b) in card.blocks.iter().enumerate() {
                    if b.text.start > e.end_byte {
                        break;
                    }
                    if b.text.start < e.start_byte || b.text.end > e.end_byte {
                        continue;
                    }
                    if let Some(at) = self.starts[i] {
                        first.get_or_insert(at);
                        last = Some(at + b.displayed(&card.text).len());
                    } else if first.is_none() && hidden.is_none() {
                        hidden = self.hidden_by[i];
                    }
                }
                item["display"] = json!({
                    "inPreview":first.is_some(), "startByte":first, "endByte":last,
                    "hiddenByBlock":if first.is_none() { hidden } else { None }
                });
                item
            })
            .collect()
    }

    pub fn task(&self, card: &CardPreview, line: usize, index: Option<usize>) -> Value {
        let block = index.or_else(|| self.tasks.get(&line).copied());
        let Some(i) = block else {
            return json!({"block":null,"inPreview":false,"hiddenByBlock":null,
                "startByte":null,"endByte":null,"captionStartByte":null});
        };
        let b = &card.blocks[i];
        let start = self.starts[i];
        let hidden = self.hidden_by[i];
        json!({"block":i,"inPreview":start.is_some(),"hiddenByBlock":hidden,
            "startByte":start,"endByte":start.map(|at|at+b.text.len()),
            "captionStartByte":start.map(|at|at+b.marker),
            "quoteDepth":b.quote_depth,"listDepth":b.list_depth})
    }
}

impl View {
    pub(super) fn stale_card(&self, node: &Node, vault: &Vault) -> bool {
        (matches!(node.kind, Kind::File { .. })
            || self
                .previews
                .get(&node.id)
                .is_some_and(|p| !p.excerpts.is_empty()))
            && self.stale_sources(vault)
    }

    pub(super) fn displayed_card(&self, id: &str, card: &CardPreview) -> Displayed {
        let mut starts = vec![None; card.blocks.len()];
        let mut text = String::new();
        if card.blocks.is_empty() {
            text.push_str(&card.text)
        } else {
            for (position, (index, b)) in card.visible_blocks().enumerate() {
                if position > 0 {
                    text.push('\n');
                }
                starts[index] = Some(text.len());
                text.push_str(b.displayed(&card.text));
            }
        }
        let tasks = card
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                if let vault::board::CardStyle::Task { line, .. } = b.style {
                    (line != 0).then_some((line, i))
                } else {
                    None
                }
            })
            .collect();
        let documents = self.document_report(card);
        let token = mcp_session::digest_hex(
            &json!([
                self.path,
                self.data.file_revision(),
                id,
                text,
                card.truncated,
                card.excerpts,
                documents,
                starts
            ])
            .to_string(),
        );
        // The last visible row before a hidden run owns its outermost
        // collapsed section, list or callout, even with nested folds.
        let mut last = None;
        let hidden_by = starts
            .iter()
            .enumerate()
            .map(|(i, at)| {
                if at.is_some() {
                    last = Some(i);
                    None
                } else {
                    last
                }
            })
            .collect();
        Displayed {
            hidden_by,
            text,
            token,
            documents,
            starts,
            tasks,
        }
    }

    pub(super) fn markdown_node(&self, n: &Node) -> bool {
        matches!(&n.kind,Kind::File{file,..} if file.to_ascii_lowercase().ends_with(".md"))
            && self
                .previews
                .get(&n.id)
                .is_some_and(|p| !p.text.is_empty() || !p.blocks.is_empty())
    }
    pub(super) fn markdown_at(&self, p: Point<Pixels>) -> bool {
        self.layer_at(p, false)
            .is_some_and(|i| self.markdown_node(&self.data.nodes[i]))
    }
    fn active_position(&self, id: &str) -> Option<Rc<Cell<Position>>> {
        let n = self.data.nodes.get(self.selected_node?)?;
        if !self.multi.is_empty() || n.id != id || self.scale() <= 0.22 {
            return None;
        }
        let rect = self.screen(n);
        let size = self.bounds.get().size;
        if rect.bottom() < px(0.)
            || rect.top() > size.height
            || rect.right() < px(0.)
            || rect.left() > size.width
        {
            return None;
        }
        let cell = self.card_scroll.borrow().get(id)?.clone();
        let p = cell.get();
        (p.scale == self.scale().min(4.)
            && p.viewport == (f32::from(rect.size.height) - 4.).max(0.))
        .then_some(cell)
    }

    pub(super) fn scrollable_card(
        &self,
        node: Div,
        mut content: Div,
        n: &Node,
        preview: &CardPreview,
        _cx: &Context<Desk>,
    ) -> Div {
        let position = self
            .card_scroll
            .borrow_mut()
            .entry(n.id.clone())
            .or_default()
            .clone();
        let scale = self.scale().min(4.);
        let viewport = (f32::from(self.screen(n).size.height) - 4.).max(0.);
        let old = position.get();
        let y = if old.scale > 0. {
            old.y * scale / old.scale
        } else {
            0.
        };
        if preview.truncated {
            content = content.child(div().text_color(rgb(0x98939e)).child("…"));
        }
        let measured = position.clone();
        let reveal = self.preview_layout(&n.id);
        let target = position.clone();
        let content = content.absolute().left_0().right_0().top(px(-y)).child(
            canvas(
                move |area, w, _| {
                    let max = (f32::from(area.size.height) - viewport).max(0.);
                    let next = Position {
                        y: y.clamp(0., max),
                        max,
                        scale,
                        viewport,
                    };
                    measured.set(next);
                    if next.y != y {
                        w.refresh()
                    }
                },
                move |area, _, w, _| {
                    let Some((layout, at, pending)) = reveal else {
                        return;
                    };
                    if let Some(pos) = layout.position_for_index(at)
                        && pending.replace(false)
                    {
                        let mut p = target.get();
                        let top = f32::from(pos.y - area.top());
                        let height = 23. * p.scale;
                        if top < p.y || top + height > p.y + p.viewport {
                            p.y = (top - (p.viewport - height).max(0.) * 0.4).clamp(0., p.max);
                            target.set(p);
                            w.refresh();
                        }
                    }
                },
            )
            .absolute()
            .inset_0(),
        );
        node.child(content).child(
            canvas(
                |_, _, _| (),
                move |area, _, w, _| {
                    let p = position.get();
                    if p.max <= 0. || p.viewport < 36. {
                        return;
                    }
                    let track = p.viewport - 22.;
                    let thumb = (track * p.viewport / (p.viewport + p.max))
                        .max(10.)
                        .min(track);
                    let top = 6. + (track - thumb) * p.y / p.max;
                    let rect = Bounds::new(
                        point(area.right() - px(6.), area.top() + px(top)),
                        size(px(3.), px(thumb)),
                    );
                    w.paint_quad(fill(rect, rgba(0x938ba699)));
                },
            )
            .absolute()
            .inset_0(),
        )
    }

    pub(super) fn start_card_scroll(&mut self, point: Point<Pixels>) -> bool {
        self.scroll_drag = None;
        if !self.viewport_ready() || self.options_open {
            return false;
        }
        let local = point - self.bounds.get().origin;
        let Some(i) = self.layer_at(local, false) else {
            return false;
        };
        let n = &self.data.nodes[i];
        let Some(cell) = self.active_position(&n.id) else {
            return false;
        };
        let rect = self.screen(n);
        let mut p = cell.get();
        let x = f32::from(rect.right() - local.x);
        let y = f32::from(local.y - rect.top()) - 8.;
        let track = p.viewport - 22.;
        // Leave the outer rim and corner for resizing. The thumb itself is inset.
        if !self.read_only && View::resize_handles(rect).any(|(_, b)| b.contains(&local)) {
            return false;
        }
        if p.max <= 0. || p.viewport < 36. || !(3. ..=12.).contains(&x) || y < 0. || y > track {
            return false;
        }
        let thumb = (track * p.viewport / (p.viewport + p.max))
            .max(10.)
            .min(track);
        let travel = track - thumb;
        if travel <= 0. || !(p.max / travel).is_finite() {
            return false;
        }
        let top = travel * p.y / p.max;
        if y < top || y > top + thumb {
            p.y = ((y - thumb * 0.5) / travel).clamp(0., 1.) * p.max;
            cell.set(p);
        }
        self.scroll_drag = Some(Drag {
            id: n.id.clone(),
            cell: Rc::downgrade(&cell),
            origin: point.y,
            start: p,
            factor: p.max / travel,
        });
        true
    }

    pub(super) fn drag_card_scroll(&mut self, y: Pixels) -> bool {
        let Some(drag) = self.scroll_drag.as_ref() else {
            return false;
        };
        if let Some(cell) = self.active_position(&drag.id)
            && drag.cell.ptr_eq(&Rc::downgrade(&cell))
            && cell.get().max == drag.start.max
            && cell.get().viewport == drag.start.viewport
            && cell.get().scale == drag.start.scale
        {
            let mut position = cell.get();
            position.y =
                (drag.start.y + f32::from(y - drag.origin) * drag.factor).clamp(0., position.max);
            cell.set(position);
        } else {
            self.scroll_drag = None;
        }
        true
    }

    pub(super) fn wheel_card(&self, point: Point<Pixels>, delta: Point<Pixels>) -> bool {
        if !self.viewport_ready()
            || self.options_open
            || delta.y == px(0.)
            || delta.x.abs() > delta.y.abs()
        {
            return false;
        }
        let Some(index) = self.selected_node else {
            return false;
        };
        if self.layer_at(point - self.bounds.get().origin, false) != Some(index) {
            return false;
        }
        self.move_card_text(|p| p.y - f32::from(delta.y))
    }

    fn move_card_text(&self, by: impl FnOnce(Position) -> f32) -> bool {
        let Some(cell) = self
            .selected_node
            .and_then(|i| self.data.nodes.get(i))
            .and_then(|n| self.active_position(&n.id))
        else {
            return false;
        };
        let mut p = cell.get();
        if p.max <= 0. {
            return false;
        }
        p.y = by(p).clamp(0., p.max);
        cell.set(p);
        true
    }

    pub(super) fn scroll_card_key(&self, key: &str) -> bool {
        if !self.viewport_ready() || self.options_open || self.find.is_some() {
            return false;
        }
        match key {
            "home" => self.move_card_text(|_| 0.),
            "end" => self.move_card_text(|p| p.max),
            "pageup" => self.move_card_text(|p| p.y - p.viewport * 0.9),
            "pagedown" => self.move_card_text(|p| p.y + p.viewport * 0.9),
            _ => false,
        }
    }

    pub(super) fn card_scroll_state(&self, id: &str) -> Value {
        let Some(cell) = self.active_position(id) else {
            return Value::Null;
        };
        let p = cell.get();
        json!({"y":p.y,"maxY":p.max,"viewportHeight":p.viewport})
    }

    pub(super) fn card_figure_report(
        &mut self,
        a: &Value,
        offset: usize,
        cache: &crate::figures::Cache,
        navigate: bool,
    ) -> chekakobs_mcp::Reply {
        let id = a["figuresFor"].as_str().ok_or("Missing node ID")?;
        let card = self.previews.get(id).ok_or("Missing preview")?;
        // Offsets refer to the displayed, unfolded text returned by previewFor.
        let mut blocks = card.visible_blocks().peekable();
        let mut base = 0;
        let mut records = Vec::new();
        let mut states = Vec::new();
        let mut selected = None;
        for (span, f) in card.visible_figures() {
            while let Some((_, b)) = blocks.next_if(|(_, b)| b.text.end <= span.start) {
                base += b.displayed(&card.text).len() + 1;
            }
            let (_, block) = blocks.peek().ok_or("Invalid Canvas figure layout")?;
            let start = base + span.start - block.text.start;
            let kind = match f.kind {
                vault::FigureKind::Inline => "inline",
                vault::FigureKind::Display => "display",
                vault::FigureKind::Mermaid => "mermaid",
            };
            let index = records.len();
            let show = self.showing_source(id, span.start, f);
            if navigate && a["figureIndex"].as_u64() == Some(index as u64) {
                selected = Some((span.start, f.clone()));
            }
            records.push(json!({"index":index,"kind":kind,"startByte":start,"endByte":start+span.len(),"source":f.source.as_ref(),"showSource":show}));
            states.push(cache.status(f));
        }
        drop(blocks);
        // Rendering can finish between reads. Keep volatile states outside the paged data.
        let token = mcp_session::digest_hex(
            &json!([self.path, self.data.file_revision(), id, card.text, records]).to_string(),
        );
        if (navigate
            || offset > 0
            || a.get("itemOffset").is_some()
            || a.get("figureToken").is_some())
            && a["figureToken"] != token
        {
            return Err("Canvas figures changed. Restart at offset zero");
        }
        if navigate {
            let (at, f) = selected.ok_or("Choose a visible figure from figuresFor")?;
            let show = a["showSource"].as_bool().ok_or("Missing showSource")?;
            if !self.reveal_figure(id, at, &f, show) {
                return Err("Refresh figuresFor");
            }
            return Ok(
                json!({"node":id,"figureIndex":a["figureIndex"],"showSource":show,"state":cache.status(&f)}),
            );
        }
        let total = records.len();
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let (items, next) = mcp_session::record_page(
            a,
            offset,
            total,
            records.into_iter().skip(offset).take(limit),
        )?;
        Ok(
            json!({"path":self.path,"revision":self.data.file_revision(),"figuresFor":id,"figureToken":token,"collection":"figures","total":total,"items":items,"nextOffset":next,"states":states,"truncated":card.truncated}),
        )
    }

    pub(super) fn card_preview_report(&self, a: &Value, scroll: bool) -> chekakobs_mcp::Reply {
        let id = a[if scroll { "scrollNode" } else { "previewFor" }]
            .as_str()
            .ok_or("Missing node ID")?;
        let card = self
            .previews
            .get(id)
            .filter(|p| !p.text.is_empty() || !p.blocks.is_empty())
            .ok_or("No Markdown preview")?;
        let display = self.displayed_card(id, card);
        let token = &display.token;
        if (scroll || a.get("itemOffset").is_some() || a.get("previewToken").is_some())
            && a["previewToken"] != *token
        {
            return Err("Refresh desktop_canvas previewFor");
        }
        if scroll {
            let requested = a["scrollY"]
                .as_f64()
                .filter(|y| y.is_finite() && *y >= 0.)
                .ok_or("Supply nonnegative scrollY")?;
            if self.active_position(id).is_none() {
                return Err("Select and display the card before scrolling");
            }
            self.move_card_text(|_| requested as f32);
            return Ok(json!({"node":id,"scroll":self.card_scroll_state(id)}));
        }
        let (items, _) = mcp_session::record_page(
            a,
            0,
            1,
            std::iter::once(
                json!({"text":display.text, "excerpts":display.excerpt_report(card), "documents":display.documents}),
            ),
        )?;
        Ok(
            json!({"path":self.path,"revision":self.data.file_revision(),"previewFor":id,"previewToken":token,"embeddedNote":card.embedded_note,"truncated":card.truncated,"scroll":self.card_scroll_state(id),"items":items}),
        )
    }
}
