use super::*;
use crate::mcp_session::{digest_hex, record_page};
use card::{Destination, Navigation};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

fn describe(destination: &Destination) -> Value {
    match destination {
        Destination::Target(PreviewTarget::File(path, row)) => {
            json!({"kind":"file","path":path,"row":row})
        }
        Destination::Target(PreviewTarget::Link(from, link)) => {
            json!({"kind":"link","from":from,"link":link})
        }
        Destination::Tag(tag) => json!({"kind":"tag","tag":tag}),
    }
}

impl Desk {
    pub(crate) fn agent_search_preview(
        &mut self,
        path: String,
        row: Option<u32>,
        origin: SearchSource,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if !self.workspace.page_preview || !origin.current(self, cx) || !self.v.can_preview(&path) {
            return Err("Enable page preview and choose a previewable result");
        }
        let pos = self.agent_preview_position(w, cx)?;
        self.begin_hover(
            PreviewTarget::File(path, row),
            pos,
            None,
            Some(origin),
            false,
            cx,
        );
        cx.notify();
        Ok(json!({"pending":true}))
    }

    pub(crate) fn mcp_hover(
        &mut self,
        host: Option<AnyWindowHandle>,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        self.validate_hover(cx);
        let read = name == "desktop_hover";
        let window = host.map(|_| w.window_handle());
        let Some(h) = self.hover.as_ref().filter(|h| h.in_window(window)) else {
            if read && a.get("token").is_none() {
                return Ok(json!({"active":false}));
            }
            return Err("Preview closed or window changed");
        };
        let token = digest_hex(&format!(
            "{}/{:?}/{:?}",
            h.serial,
            h.target,
            window.map(|w| w.window_id())
        ));
        if (!read || a.get("token").is_some()) && a["token"] != token {
            return Err("Preview changed. Refresh desktop_hover");
        }
        let title = Destination::Target(h.target.clone());
        if read {
            let mut answer = json!({"active":true,"token":token,"pending":h.result.is_none(),"title":describe(&title),
                "rendered":h.bounds.get().is_some(),"y":-f32::from(h.scroll.offset().y),"maxY":f32::from(h.scroll.max_offset().y)});
            match &h.result {
                None => {}
                Some(Err(message)) => answer["error"] = json!(message),
                Some(Ok(data)) => {
                    answer["path"] = json!(data.path);
                    if let Some((_, [width, height])) = &data.picture {
                        answer["image"] =
                            json!({"width":width,"height":height,"description":data.text});
                    } else {
                        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
                        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                        let total = visible_lines(&data.lines).count();
                        let records=visible_lines(&data.lines).skip(offset).take(limit).map(|(row,line)|{
                            let targets=Navigation::targets(line).iter().enumerate().map(|(index,(range,dest))|{
                                json!({"index":index,"label":line.text.get(range.clone()),"destination":describe(dest)})
                            }).collect::<Vec<_>>();
                            json!({"row":row,"text":line.text,"targets":targets})
                        });
                        let (items, next) = record_page(a, offset, total, records)?;
                        answer["items"] = json!(items);
                        answer["nextOffset"] = json!(next);
                        answer["total"] = json!(total);
                    }
                }
            }
            return Ok(answer);
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        for key in ["y", "row", "index", "modified", "window"] {
            if a.get(key).is_some()
                && !match key {
                    "y" => op == "scroll",
                    "row" | "index" => op == "follow",
                    _ => matches!(op, "open" | "follow"),
                }
            {
                return Err("Unexpected preview argument");
            }
        }
        if op == "close" {
            self.dismiss_hover(cx);
            return Ok(json!({"closed":true}));
        }
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
            || !self.workspace.page_preview
        {
            return Err("Preview unavailable");
        }
        let data = h
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .ok_or("Wait for a successful preview")?;
        let number = |key: &str| {
            a[key]
                .as_u64()
                .map(|n| n as usize)
                .ok_or("Missing preview coordinate or index")
        };
        let dest = match op {
            "scroll" => {
                let y = px(number("y")? as f32).min(h.scroll.max_offset().y);
                h.scroll.set_offset(point(px(0.), -y));
                cx.notify();
                return Ok(json!({"dispatched":true}));
            }
            "open" => title,
            "follow" => {
                let row = number("row")?;
                let (_, line) = visible_lines(&data.lines)
                    .find(|(i, _)| *i == row)
                    .ok_or("Hidden or missing preview row")?;
                Navigation::targets(line)
                    .into_iter()
                    .nth(number("index")?)
                    .ok_or("No such preview link")?
                    .1
            }
            _ => return Err("Unknown preview operation"),
        };
        let pop = a["window"] == true;
        if pop && !matches!(dest, Destination::Target(PreviewTarget::Link(..))) {
            return Err("Only links support window");
        }
        let mods = Modifiers {
            control: pop || a["modified"] == true,
            shift: pop,
            alt: pop,
            ..Default::default()
        };
        let nav = Navigation::new(h, host);
        // Release the Desk borrow before the same callback used by the title and links.
        w.defer(cx, move |w, cx| nav.visit(dest, mods, w, cx));
        Ok(json!({"dispatched":true}))
    }
}

impl Desk {
    pub(super) fn agent_preview_position(
        &self,
        w: &Window,
        cx: &App,
    ) -> Result<Point<Pixels>, &'static str> {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
        {
            return Err("Finish the current interaction");
        }
        let viewport = w.viewport_size();
        let size = preview_size(viewport).ok_or("Window too small for preview")?;
        let pos = point(
            (viewport.width - size.width) * 0.5 - px(12.),
            (viewport.height - size.height) * 0.5 - px(16.),
        );
        Ok(pos)
    }
}
