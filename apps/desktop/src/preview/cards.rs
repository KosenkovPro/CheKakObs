use super::*;
use crate::mcp_session::{digest_hex, record_page};
use serde_json::{Value, json};

fn row_record(card: usize, line: usize, row: usize, r: &vault::LiveRow) -> Value {
    let links = r
        .links
        .iter()
        .enumerate()
        .map(|(i, l)| {
            json!({
                "link":i,"label":r.text.get(l.range.clone()),"from":l.from,"target":l.target
            })
        })
        .collect::<Vec<_>>();
    let markers = r
        .markers
        .iter()
        .enumerate()
        .map(|(index, m)| {
            let mut value = match &m.kind {
                vault::LiveMarkerKind::Tag(tag) => json!({"kind":"tag","tag":tag}),
                vault::LiveMarkerKind::Footnote { number, row, back } => {
                    json!({"kind":"footnote","number":number,"sourceRow":row,"return":back})
                }
            };
            value["marker"] = json!(index);
            value["path"] = json!(m.origin.path);
            value["label"] = json!(r.text.get(m.range.clone()));
            value
        })
        .collect::<Vec<_>>();
    let task = r
        .task
        .as_ref()
        .map(|t| json!({"path":t.path,"sourceRow":t.row,"done":t.done}));
    json!({"card":card,"line":line,"row":row,"text":r.text,"depth":r.depth,"continuation":r.continuation,"heading":r.heading,"links":links,"markers":markers,"task":task})
}

impl Desk {
    pub(super) fn note_cards(
        &self,
        t: &Tab,
        window: Option<AnyWindowHandle>,
        name: &str,
        a: &Value,
        cx: &mut Context<Self>,
    ) -> Result<(Value, Option<NoteAction>), &'static str> {
        let read = name == "desktop_note_cards";
        let Some((page, visible, generation)) = t.visible_note_cards(cx)? else {
            if !read || a.get("token").is_some() {
                return Err("Cards changed. Refresh desktop_note_cards");
            }
            return Ok((
                json!({"note":t.n.path,"total":0,"items":[],"nextOffset":null}),
                None,
            ));
        };
        // A new immutable page receives a new serial even if its anchors did not move.
        let token = digest_hex(&format!(
            "{:?}/{:?}/{generation}/{visible:?}/{}",
            t.e.entity_id(),
            window.map(|w| w.window_id()),
            t.n.path
        ));
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (!read || offset > 0 || a.get("itemOffset").is_some() || a.get("token").is_some())
            && a["token"] != token
        {
            return Err("Cards changed. Refresh desktop_note_cards");
        }
        if read {
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let total = visible
                .iter()
                .map(|&(i, p)| page.cards[i].page_rows(p).len())
                .sum();
            let rows = visible
                .iter()
                .flat_map(|&(i, p)| {
                    let card = &page.cards[i];
                    card.page_rows(p)
                        .iter()
                        .enumerate()
                        .map(move |(j, r)| (i, card, p, j + card.page_start(p), r))
                })
                .skip(offset)
                .take(limit)
                .map(|(i, card, p, j, r)| {
                    let mut row = row_record(i, card.line, j, r);
                    row["page"] = json!(p);
                    row["pages"] = json!(card.page_count());
                    row["rowCount"] = json!(card.rows.len());
                    row
                });
            let (items, next) = record_page(a, offset, total, rows)?;
            return Ok((
                json!({"note":t.n.path,"token":token,"cards":visible.len(),"total":total,"items":items,"nextOffset":next}),
                None,
            ));
        }
        let number = |key: &str| {
            a[key]
                .as_u64()
                .map(|n| n as usize)
                .ok_or("Missing card coordinate")
        };
        let index = number("card")?;
        let &(_, sheet) = visible
            .iter()
            .find(|(i, _)| *i == index)
            .ok_or("Card unavailable")?;
        let card = &page.cards[index];
        let op = a["operation"].as_str().ok_or("Missing card action")?;
        for key in [
            "page",
            "row",
            "path",
            "done",
            "link",
            "target",
            "destination",
            "marker",
            "tag",
            "toggle",
        ] {
            let valid = match key {
                "page" => op == "page",
                "row" => !matches!(op, "reveal" | "page"),
                "path" => matches!(op, "task" | "tag" | "footnote"),
                "marker" => matches!(op, "tag" | "footnote"),
                "tag" | "toggle" => op == "tag",
                "done" => op == "task",
                "destination" => op == "follow",
                _ => matches!(op, "preview" | "follow"),
            };
            if !valid && a.get(key).is_some() {
                return Err("Unexpected card argument");
            }
        }
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
            || self.v.changed(&t.n.path, &t.n.rev)
        {
            return Err("Source changed or busy");
        }
        let dispatched = json!({"dispatched":true});
        if op == "reveal" {
            live::video::reveal_embed(card.range.start, &t.e, cx);
            cx.notify();
            return Ok((dispatched, None));
        }
        if op == "page" {
            self.turn_card_page(
                t.e.entity_id(),
                window,
                &page,
                index,
                sheet,
                number("page")?,
                cx,
            )?;
            return Ok((dispatched, None));
        }
        let row_number = number("row")?;
        if card.row_page(row_number) != Some(sheet) {
            return Err("Choose a row on the current card page");
        }
        let row = card.rows.get(row_number).ok_or("Missing card row")?;
        if matches!(op, "tag" | "footnote") {
            let marker = row
                .markers
                .get(number("marker")?)
                .filter(|m| a["path"] == m.origin.path)
                .ok_or("Check marker and source path")?;
            match &marker.kind {
                vault::LiveMarkerKind::Tag(tag)
                    if op == "tag" && self.workspace.search_enabled && a["tag"] == tag.as_str() => {
                }
                vault::LiveMarkerKind::Footnote { .. } if op == "footnote" => {}
                _ => return Err("Marker changed or unavailable"),
            }
            if !self.current_link_origin(&t.n.path, &marker.origin.path, &page.sources, cx) {
                return Err("Embedded note changed");
            }
            return Ok((
                dispatched,
                Some(NoteAction::CardMarker(
                    page.clone(),
                    marker.clone(),
                    a["toggle"] == true,
                )),
            ));
        }
        if op == "task" {
            let task = row
                .task
                .as_ref()
                .filter(|t| a["path"] == t.path)
                .ok_or("Check task row and path")?;
            if !self.current_link_origin(&t.n.path, &task.path, &page.sources, cx) {
                return Err("Task source changed");
            }
            if task.done == a["done"].as_bool().ok_or("Supply desired done")? {
                return Ok((json!({"unchanged":true}), None));
            }
            // A reference back to the editor must use its undo stack, never a separate file write.
            if task.path == t.n.path {
                let mut mark = None;
                t.each_inline_span(cx, |line, range, style| {
                    if line == task.row as usize
                        && matches!(style,vault::LiveStyle::Task(done) if *done==task.done)
                    {
                        mark = Some(range.start + 1)
                    }
                })?;
                return Ok((
                    dispatched,
                    Some(NoteAction::EditorTask(mark.ok_or("Task changed")?)),
                ));
            }
            return Ok((
                dispatched,
                Some(NoteAction::CardTask(page.clone(), task.clone())),
            ));
        }
        let link = row
            .links
            .get(number("link")?)
            .filter(|l| a["target"] == l.target)
            .ok_or("Check link index and target")?;
        if !self.current_link_origin(&t.n.path, &link.from, &page.sources, cx) {
            return Err("Embedded link source changed");
        }
        let from = link.from.clone();
        let target = link.target.clone();
        if op == "preview" && self.workspace.page_preview {
            return Ok((
                json!({"pending":true}),
                Some(NoteAction::CardPreview(
                    PreviewTarget::Link(from, target),
                    (Arc::downgrade(&page), index, sheet),
                )),
            ));
        }
        if op != "follow" {
            return Err("Action unavailable. Check page preview settings");
        }
        let cmd = match a["destination"].as_str().unwrap_or("current") {
            "current" => Cmd::Link(from, target),
            "tab" => Cmd::LinkBeside(from, target),
            "window" => Cmd::WindowLink(from, target),
            _ => return Err("Unknown destination"),
        };
        Ok((dispatched, Some(NoteAction::CardLink(page, cmd))))
    }
}
