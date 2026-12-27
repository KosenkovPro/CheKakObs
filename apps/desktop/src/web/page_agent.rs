use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

impl Desk {
    pub(crate) fn window_move_pending(&self) -> bool {
        Rc::weak_count(&self.window_openings) > 0
            || self
                .web
                .items
                .iter()
                .any(|p| p.opening || p.detach_when_ready.is_some())
    }

    pub(crate) fn move_page_window(
        &mut self,
        i: usize,
        op: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let p = self.web.items.get(i).ok_or("Page closed")?;
        if self.window_move_pending()
            || self.web_obscured()
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
        {
            return Err("Finish current operation before moving the page");
        }
        match op {
            "detach" if p.host.is_none() && (p.browser.is_some() || p.portable.is_some()) => {
                self.detach_page(i, w, cx);
                if !self.web.items[i].opening {
                    return Err("Could not start opening the page window");
                }
            }
            "dock" if p.host.is_some() => {
                self.dock_web(i, w, cx);
                if self.web.items[i].host.is_some() {
                    return Err("Could not return the page");
                }
            }
            _ => return Err("Use detach on an embedded page or dock on its separate window"),
        }
        Ok(())
    }

    pub(crate) fn mcp_page(
        &mut self,
        i: usize,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let p = self.web.items.get_mut(i).ok_or("Page closed")?;
        if p.video.is_some() {
            return Err("Use desktop_video for local video");
        }
        // Consume queued navigation events before considering a reader snapshot for saving.
        if p.poll(&self.v, self.workspace.links.markdown, cx) {
            cx.notify()
        }
        let p = &self.web.items[i];
        let text = p.text.as_deref();
        let hidden = self.web_obscured()
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag();
        let busy = self.window_move_pending() || hidden;
        let mut actions = vec![];
        if !busy {
            actions.extend(["close", "focus"]);
            if p.browser.is_some() {
                actions.push(if p.host.is_some() { "dock" } else { "detach" });
                actions.extend(["back", "forward", "reload"]);
                if text.is_some() {
                    actions.extend(["page", "save"]);
                    if p.host.is_none() && self.web.active == Some(i) {
                        actions.push("clip")
                    }
                } else if p.loaded && !p.reader_pending {
                    actions.push("reader")
                }
            }
        }
        let mut state = json!({"view":a["view"],"title":p.title,"url":p.url,"loaded":p.loaded,"active":self.web.active==Some(i),
            "detached":p.host.is_some(),"busy":busy,"readerPending":p.reader_pending,"reader":text.is_some(),
            "message":p.message,"blocked":p.blocked,"folder":self.workspace.web_folder,"actions":actions});
        let token = crate::mcp_session::digest_hex(
            &json!([
                p.player_id,
                p.generation,
                state,
                text.map(crate::mcp_session::digest_hex)
            ])
            .to_string(),
        );
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (name == "desktop_web_control" || a.get("token").is_some() || offset != 0)
            && a["token"] != token
        {
            return Err("Web page changed. Refresh desktop_views and desktop_web");
        }
        if name == "desktop_web" {
            state["token"] = json!(token);
            let body = text.unwrap_or_default();
            if !body.is_char_boundary(offset) {
                return Err("Use nextOffset from the same reader snapshot");
            }
            let end = body.floor_char_boundary(offset + 16384);
            state["text"] = json!(text.map(|s| &s[offset..end]));
            state["nextOffset"] = json!((end < body.len()).then_some(end));
            return Ok(state);
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        if !actions.contains(&op) {
            return Err("Operation unavailable on this page");
        }
        match op {
            "focus" => {
                if let Some(h) = p.host {
                    h.update(cx, |_, window, _| window.activate_window())
                        .map_err(|_| "Window closed")?
                } else {
                    w.activate_window();
                    self.focus_web_tab(i, w, cx)
                }
            }
            "save" => {
                let path = self
                    .save_reader_copy(i, w, cx)
                    .ok_or("Could not save copy. Refresh desktop_web for the message")?;
                return Ok(json!({"saved":true,"path":path}));
            }
            "detach" | "dock" => self.move_page_window(i, op, w, cx)?,
            _ => {
                let command = match op {
                    "back" => Op::Back,
                    "forward" => Op::Forward,
                    "reload" => Op::Reload,
                    "reader" | "page" => Op::Reader,
                    "clip" => Op::Clip,
                    "close" => Op::Close,
                    _ => return Err("Unknown web action"),
                };
                self.page_op(i, command, w, cx)
            }
        }
        Ok(json!({"dispatched":true}))
    }
}
