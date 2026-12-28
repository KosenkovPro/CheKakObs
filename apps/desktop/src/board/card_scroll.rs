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

impl View {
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
                |_, _, _, _| (),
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
        if p.max <= 0. || p.viewport < 36. || !(3. ..=12.).contains(&x) || y < 0. || y > track {
            return false;
        }
        let thumb = (track * p.viewport / (p.viewport + p.max))
            .max(10.)
            .min(track);
        let travel = track - thumb;
        let top = travel * p.y / p.max;
        if y < top || y > top + thumb {
            p.y = ((y - thumb * 0.5) / travel).clamp(0., 1.) * p.max;
            cell.set(p);
        }
        self.scroll_drag = Some((point.y, p.y, p.max / travel));
        true
    }

    pub(super) fn drag_card_scroll(&self, y: Pixels) -> bool {
        let Some((origin, start, factor)) = self.scroll_drag else {
            return false;
        };
        self.move_card_text(|_| start + f32::from(y - origin) * factor)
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
        let mut text = String::new();
        if card.blocks.is_empty() {
            text.push_str(&card.text)
        } else {
            let mut first = true;
            for (_, b) in card.visible_blocks() {
                if !first {
                    text.push('\n')
                }
                first = false;
                text.push_str(b.displayed(&card.text));
            }
        }
        let token = mcp_session::digest_hex(
            &json!([
                self.path,
                self.data.file_revision(),
                id,
                text,
                card.truncated
            ])
            .to_string(),
        );
        if (scroll || a.get("itemOffset").is_some() || a.get("previewToken").is_some())
            && a["previewToken"] != token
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
        let (items, _) = mcp_session::record_page(a, 0, 1, std::iter::once(json!({"text":text})))?;
        Ok(
            json!({"path":self.path,"revision":self.data.file_revision(),"previewFor":id,"previewToken":token,"truncated":card.truncated,"scroll":self.card_scroll_state(id),"items":items}),
        )
    }
}
