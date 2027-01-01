use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

pub(crate) enum Dispatch {
    Start,
    Step(Action),
}

pub(crate) fn request(
    desk: &Desk,
    show: Option<&Show>,
    source: Option<&Tab>,
    name: &str,
    a: &Value,
    w: &Window,
    cx: &App,
) -> Result<(Value, Option<Dispatch>), &'static str> {
    let v = &desk.v;
    let write = name == "desktop_slide_control";
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    let limit = a["limit"].as_u64().unwrap_or(25) as usize;
    let checked = write || offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some();
    let Some(s) = show else {
        let Some(t) = source.filter(|t| {
            !t.opening
                && t.conflict.is_none()
                && !t.e.read(cx).is_composing()
                && !desk.mcp_dialog_except_slides()
                && !cx.has_active_drag()
        }) else {
            return if checked {
                Err("Presentation source unavailable. Refresh desktop_slides.")
            } else {
                Ok((json!({"phase":"closed","canStart":false}), None))
            };
        };
        let token = digest_hex(
            &json!([
                "start",
                format!("{:?}", w.window_handle().window_id()),
                format!("{:?}", t.e.entity_id()),
                t.n.path,
                digest_hex(&t.e.read(cx).value().to_string()),
                desk.workspace.strict_line_breaks,
                desk.appearance.language
            ])
            .to_string(),
        );
        return closed(a, write, &token, &t.n.path);
    };
    let count = s.deck.count();
    let token = digest_hex(
        &json!([
            format!("{:?}", s.source),
            s.generation,
            s.deck.path(),
            s.index,
            s.overview
        ])
        .to_string(),
    );
    if checked && a["token"] != token {
        return Err("Presentation changed. Refresh desktop_slides.");
    }
    if write {
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        if a.get("number").is_some() != matches!(op, "go" | "highlight")
            || a.get("y").is_some() != (op == "scroll")
        {
            return Err("Specify number for go or highlight and y only for scroll");
        }
        if a.get("row").is_some() != (op == "follow") || a.get("span").is_some() != (op == "follow")
        {
            return Err("Supply row and span only for follow");
        }
        let action = match op {
            "return" if s.overview.is_none() && !s.history.is_empty() => Action::Return,
            "follow" if s.overview.is_none() => {
                let row = a["row"].as_u64().ok_or("Missing row")? as usize;
                let span = a["span"].as_u64().ok_or("Missing span")? as usize;
                s.link(v, row, span)
                    .ok_or("No local slide link at this position")?;
                Action::Follow(s.generation, row, span)
            }
            "close" => Action::Close,
            "cancelNumber" if s.number > 0 => Action::Number(0),
            "openHighlighted" if s.overview.is_some() => Action::Go(s.highlighted),
            "highlight" if s.overview.is_none() => return Err("Open the overview first"),
            "go" | "highlight" => {
                let n = a["number"].as_u64().ok_or("Missing number")? as usize;
                if !(1..=count).contains(&n) {
                    return Err("Slide number out of range");
                }
                if op == "highlight" {
                    Action::Highlight(n - 1)
                } else {
                    Action::Go(n - 1)
                }
            }
            "overview" if s.overview.is_none() => Action::Overview(s.index / PAGE * PAGE),
            "back" if s.overview.is_some() => Action::Go(s.index),
            "scroll" => Action::Scroll(a["y"].as_u64().ok_or("Missing scroll offset")? as f32),
            "first" | "last" | "next" | "previous" => {
                let (at, step, last) = if let Some(start) = s.overview {
                    (start, PAGE, s.last_page())
                } else {
                    (s.index, 1, count - 1)
                };
                let to = match op {
                    "first" => 0,
                    "last" => last,
                    "previous" => at.saturating_sub(step),
                    _ => (at + step).min(last),
                };
                if s.overview.is_some() {
                    Action::Overview(to)
                } else {
                    Action::Go(to)
                }
            }
            _ => return Err("Unavailable slide action"),
        };
        return Ok((json!({"dispatched":true}), Some(Dispatch::Step(action))));
    }
    let total = s
        .overview
        .map_or(s.rows.len(), |start| (count - start).min(PAGE));
    if offset > total {
        return Err("Invalid slide offset");
    }
    let records=(offset..total).take(limit).map(|i|{
        if let Some(start)=s.overview{
            let index=start+i;
            return json!({"number":index+1,"label":s.deck.label(index),"current":index==s.index,"highlighted":index==s.highlighted})
        }
        let row=&s.rows[i];
        let images=row.picture.iter().chain(row.spans.iter().filter_map(|(_,span)|match span{
            vault::Inline::Picture(pic)=>Some(pic),_=>None
        })).map(|pic|&pic.path).collect::<Vec<_>>();
        let links=row.spans.iter().enumerate().filter_map(|(span,(range,_))|{
            let target=s.link(v,i,span)?;
            Some(json!({"span":span,"target":target,"label":row.text.get(range.clone())}))
        }).collect::<Vec<_>>();
        json!({"index":i,"links":links,"truncated":row.layout.truncated,"text":row.text,"heading":row.heading_level,"paragraphGapRows":row.layout.paragraph_gap_rows,"images":images,"code":row.code.is_some(),"taskDone":row.task.as_ref().map(|t|t.done),"embedWarning":row.embed_warning})
    });
    let (items, next) = record_page(a, offset, total, records)?;
    Ok((
        json!({"phase":if s.overview.is_some(){"overview"}else{"slide"},"token":token,"path":s.deck.path(),"strictLineBreaks":s.deck.strict_line_breaks(),
    "pendingRevealRow":s.reveal.get().filter(|a|a.aligned.is_none()).map(|a|a.row),"anchorRow":s.reveal.get().map(|a|a.row),"warning":s.warning,"canReturn":s.overview.is_none() && !s.history.is_empty(),
    "number":s.index+1,"pendingNumber":(s.number>0).then_some(s.number),"count":count,"overviewStart":s.overview.map(|start|start+1),"highlightedNumber":s.overview.map(|_|s.highlighted+1),
    "scrollY":-f32::from(s.current_scroll().offset().y),"maxScrollY":f32::from(s.current_scroll().max_offset().y),
    "items":items,"total":total,"nextOffset":next}),
        None,
    ))
}

fn closed(
    a: &Value,
    write: bool,
    token: &str,
    path: &str,
) -> Result<(Value, Option<Dispatch>), &'static str> {
    if (write || a.get("token").is_some()) && a["token"] != token {
        return Err("Presentation source changed. Refresh desktop_slides.");
    }
    if a.get("itemOffset").is_some() || a["offset"].as_u64().unwrap_or(0) != 0 {
        return Err("Presentation closed");
    }
    if !write {
        return Ok((
            json!({"phase":"closed","canStart":true,"path":path,"token":token}),
            None,
        ));
    }
    if a["operation"] != "start"
        || ["row", "span", "number", "y"]
            .iter()
            .any(|key| a.get(*key).is_some())
    {
        return Err("Use start without slide arguments for a closed presentation");
    }
    Ok((json!({"dispatched":true}), Some(Dispatch::Start)))
}

impl Desk {
    pub(crate) fn mcp_slides(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if let Some(show) = &self.slides
            && (!self.workspace.slides
                || self
                    .tabs
                    .get(self.active)
                    .is_none_or(|t| t.e.entity_id() != show.source))
        {
            return Err("Presentation source changed");
        }
        let source = self.tabs.get(self.active).filter(|_| {
            self.slides.is_none()
                && self.enabled(&Cmd::Slides)
                && !self.special_view()
                && self.selected_link(false).is_none()
        });
        let (reply, action) = request(self, self.slides.as_ref(), source, name, a, w, cx)?;
        match action {
            Some(Dispatch::Start) => {
                self.start_slides(w, cx);
                if self.slides.is_none() {
                    return Err("Failed to open presentation");
                }
            }
            Some(Dispatch::Step(action)) => self.slide_to(action, w, cx),
            None => {}
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_requires_the_closed_source_token_and_no_slide_coordinates() {
        let (snapshot, action) = closed(&json!({}), false, "fresh", "Deck.md").unwrap();
        assert!(action.is_none());
        assert_eq!(snapshot["canStart"], true);
        let start = json!({"operation":"start", "token":snapshot["token"]});
        assert!(matches!(
            closed(&start, true, "fresh", "Deck.md"),
            Ok((_, Some(Dispatch::Start)))
        ));
        assert!(closed(&start, true, "edited", "Deck.md").is_err());
        for key in ["number", "row", "span", "y", "offset", "itemOffset"] {
            let mut invalid = start.clone();
            invalid[key] = json!(1);
            assert!(closed(&invalid, true, "fresh", "Deck.md").is_err());
        }
        for invalid in [
            json!({"operation":"start"}),
            json!({"operation":"next","token":"fresh"}),
        ] {
            assert!(closed(&invalid, true, "fresh", "Deck.md").is_err());
        }
    }
}
