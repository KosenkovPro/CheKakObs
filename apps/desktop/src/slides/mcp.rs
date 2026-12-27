use super::*;
use crate::mcp_session::{digest_hex, record_page};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

pub(crate) fn request(
    show: Option<&Show>,
    name: &str,
    a: &Value,
) -> Result<(Value, Option<Action>), &'static str> {
    let write = name == "desktop_slide_control";
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    let limit = a["limit"].as_u64().unwrap_or(25) as usize;
    let checked = write || offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some();
    let Some(s) = show else {
        return if checked {
            Err("Presentation closed")
        } else {
            Ok((json!({"phase":"closed"}), None))
        };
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
        if a.get("number").is_some() != (op == "go") || a.get("y").is_some() != (op == "scroll") {
            return Err("Specify number only for go and y only for scroll");
        }
        let action = match op {
            "close" => Action::Close,
            "cancelNumber" if s.number > 0 => Action::Number(0),
            "go" => {
                let n = a["number"].as_u64().ok_or("Missing number")? as usize;
                if !(1..=count).contains(&n) {
                    return Err("Slide number out of range");
                }
                Action::Go(n - 1)
            }
            "overview" if s.overview.is_none() => Action::Overview(s.index / PAGE * PAGE),
            "back" if s.overview.is_some() => Action::Go(s.index),
            "scroll" if s.overview.is_none() => {
                Action::Scroll(a["y"].as_u64().ok_or("Missing scroll offset")? as f32)
            }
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
        return Ok((json!({"dispatched":true}), Some(action)));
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
            return json!({"number":index+1,"label":s.deck.label(index),"current":index==s.index})
        }
        let row=&s.rows[i];
        let images=row.picture.iter().chain(row.spans.iter().filter_map(|(_,span)|match span{
            vault::Inline::Picture(pic)=>Some(pic),_=>None
        })).map(|pic|&pic.path).collect::<Vec<_>>();
        json!({"index":i,"text":row.text,"heading":row.heading_level,"images":images,"code":row.code.is_some(),"taskDone":row.task.as_ref().map(|t|t.done),"embedWarning":row.embed_warning})
    });
    let (items, next) = record_page(a, offset, total, records)?;
    Ok((
        json!({"phase":if s.overview.is_some(){"overview"}else{"slide"},"token":token,"path":s.deck.path(),
    "number":s.index+1,"pendingNumber":(s.number>0).then_some(s.number),"count":count,"overviewStart":s.overview.map(|start|start+1),
    "scrollY":-f32::from(s.scroll.offset().y),"maxScrollY":f32::from(s.scroll.max_offset().y),
    "items":items,"total":total,"nextOffset":next}),
        None,
    ))
}

impl Desk {
    pub(crate) fn mcp_slides(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if let Some(show) = &self.slides {
            if !self.workspace.slides
                || self
                    .tabs
                    .get(self.active)
                    .is_none_or(|t| t.e.entity_id() != show.source)
            {
                return Err("Presentation source changed");
            }
        }
        let (reply, action) = request(self.slides.as_ref(), name, a)?;
        if let Some(action) = action {
            self.slide_to(action, w, cx);
        }
        Ok(reply)
    }
}
