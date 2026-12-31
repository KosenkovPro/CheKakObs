use super::*;
use crate::search_panel::{SearchOpen, SearchPlace};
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

    pub(crate) fn page_window_menu(&self, i: usize) -> Option<(&'static str, &'static str)> {
        let p = self.web.items.get(i)?;
        let lang = self.appearance.language;
        if p.host.is_some() {
            Some((
                lang.text("Вернуть в главное окно", "Return to main window"),
                "dock",
            ))
        } else if !p.suspended && (p.text_only || p.browser.is_some() || p.portable.is_some()) {
            Some((
                lang.text("Переместить в новое окно", "Move to new window"),
                "detach",
            ))
        } else {
            None
        }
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
            "detach"
                if p.host.is_none()
                    && (p.text_only || p.browser.is_some() || p.portable.is_some()) =>
            {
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

    pub(crate) fn mcp_open_web(
        &mut self,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if a["reviewed"] != true {
            return Err("Review the exact destination first");
        }
        let placement = match a.get("paneType").map(Value::as_str) {
            None | Some(Some("default" | "tab")) => SearchOpen::Duplicate,
            Some(Some("window")) => SearchOpen::WINDOW,
            Some(Some("right")) => SearchOpen::split(false),
            Some(Some("down")) => SearchOpen::split(true),
            _ => return Err("Unknown web placement"),
        };
        self.open_internal_web(a["url"].as_str().ok_or("Missing URL")?, placement, w, cx)
    }

    pub(crate) fn open_internal_web(
        &mut self,
        raw: &str,
        placement: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if self.window_move_pending()
            || self.web_obscured()
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || !self.workspace.web
            || !self.enabled(&Cmd::Web)
        {
            return Err("Web viewer disabled or desktop busy");
        }
        let url = vault::web::address(raw)
            .map_err(|_| "Expected an HTTP(S) address without credentials")?;
        if vault::web::Filter::parse(&self.workspace.web_domains)
            .map_err(|_| "Invalid domain filter")?
            .blocks(&url)
        {
            return Err("Domain blocked in settings");
        }
        let (pane_type, peer) = match placement {
            SearchOpen::Place(SearchPlace::Split { down }) => {
                let target = self
                    .new_page_group(down, w, cx)
                    .ok_or("Cannot create web group")?;
                (if down { "down" } else { "right" }, Some(target))
            }
            SearchOpen::WINDOW => ("window", None),
            _ => ("tab", None),
        };
        let count = self.web.items.len();
        // Keep the source pane selected while the new WebView2 controller
        // starts. The deferred detach follows the page identity, not its index.
        if let Some(peer) = peer {
            let mut page = self.start_page(url, None, Default::default(), w, cx);
            let row = if peer == PaneTarget::Secondary {
                &mut self.main_links[1]
            } else {
                &mut peer.pane_mut(self).ok_or("Web group closed")?.branch_links
            };
            page.group = Arc::downgrade(&row.group);
            row.web = Some(Rc::downgrade(&page.life));
            self.web.items.push(page);
            cx.notify();
        } else if placement == SearchOpen::WINDOW {
            if !self.guard_file_edit(cx) {
                return Err("Finish editing the document first");
            }
            let mut page = self.start_page(url, None, Default::default(), w, cx);
            let ready = page.text_only || page.browser.is_some();
            if !ready {
                page.detach_when_ready = Some((w.window_handle(), std::time::Instant::now()));
            }
            self.web.items.push(page);
            if ready {
                self.detach_page(count, w, cx);
            }
            cx.notify();
        } else {
            self.open_view(url, None, Default::default(), w, cx);
        }
        let page = self.web.items.get(count).ok_or("Could not open web tab")?;
        Ok(
            json!({"dispatched":true,"textOnly":page.text_only,"pagePosition":count+1,
            "paneType":pane_type,
            "pending":page.opening || page.detach_when_ready.is_some()}),
        )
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
            if !p.suspended && (p.text_only || p.browser.is_some()) {
                actions.push(if p.host.is_some() { "dock" } else { "detach" });
                if p.can_move(Op::Back) {
                    actions.push("back");
                }
                if p.can_move(Op::Forward) {
                    actions.push("forward");
                }
                if !p.nav.links.is_empty() {
                    actions.push("follow");
                    actions.push("revealLink");
                    if p.nav.focus.is_some() {
                        actions.push("clearLink");
                    }
                }
                if text.is_some()
                    && p.loaded
                    && p.presented.get()
                    && p.nav.scroll.bounds().size.height > px(0.)
                {
                    actions.push("scroll");
                }
                if !p.text_only || !p.reader_pending {
                    actions.push("reload");
                }
                if text.is_some() {
                    actions.extend(["select", "selectAll"]);
                    if p.host.is_some() || self.web.active == Some(i) {
                        actions.push("find");
                        if let Some(f) = &p.find {
                            actions.push("closeFind");
                            if f.current().is_some() {
                                actions.extend(["findNext", "findPrevious", "selectMatch"]);
                            }
                        }
                    }
                    if p.selected().is_some() {
                        actions.extend(["clearSelection", "copy", "revealStart", "revealEnd"]);
                    }
                    if !p.text_only {
                        actions.push("page");
                    }
                    actions.push("save");
                    if p.host.is_none() && self.web.active == Some(i) {
                        actions.push("clip")
                    }
                } else if !p.text_only && p.loaded && !p.reader_pending {
                    actions.push("reader")
                }
            }
        }
        let mut state = json!({"view":a["view"],"title":p.title,"url":p.url,"loaded":p.loaded,"active":self.web.active==Some(i),
            "detached":p.host.is_some(),"windowPending":p.opening || p.detach_when_ready.is_some(),"failed":p.failed,"busy":busy,"textOnly":p.text_only,"readerPending":p.reader_pending,"reader":text.is_some(),
            "find":p.find.as_ref().map(find::Find::state),"selection":p.selected(),"textBytes":text.map(str::len),"focusedLink":p.nav.focus,"linkCount":p.nav.links.len(),"linksTruncated":p.nav.truncated,"message":p.message,"blocked":p.blocked,"folder":self.workspace.web_folder,"actions":actions});
        let token = crate::mcp_session::digest_hex(
            &json!([
                p.player_id,
                p.generation,
                self.workspace.web_domains,
                state,
                text.map(crate::mcp_session::digest_hex)
            ])
            .to_string(),
        );
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (name == "desktop_web_control"
            || a.get("token").is_some()
            || a.get("itemOffset").is_some()
            || offset != 0)
            && a["token"] != token
        {
            return Err("Web page changed. Refresh desktop_views and desktop_web");
        }
        if name == "desktop_web" {
            state["token"] = json!(token);
            if text.is_some() && p.loaded && p.presented.get() {
                state["scrollY"] = json!(-f32::from(p.nav.scroll.offset().y));
                state["maxScrollY"] = json!(f32::from(p.nav.scroll.max_offset().y));
            }
            if a["links"] == true {
                if a["selectedText"] == true {
                    return Err("Choose links or selectedText");
                }
                let links = &p.nav.links;
                if offset > links.len() {
                    return Err("Invalid link offset");
                }
                let limit = a["limit"].as_u64().unwrap_or(25) as usize;
                let filter = p.filter.borrow();
                let rows=links.iter().enumerate().skip(offset).take(limit).map(|(index,link)|{
                    json!({"index":index,"url":link.url,"range":link.range,"blocked":filter.blocks(&link.url),
                        "label":text.and_then(|t|t.get(link.range.clone())).map(|t|t.chars().take(240).collect::<String>())})
                });
                let (items, next) = crate::mcp_session::record_page(a, offset, links.len(), rows)?;
                state["items"] = json!(items);
                state["nextOffset"] = json!(next);
                return Ok(state);
            }
            if a.get("itemOffset").is_some() || a.get("limit").is_some() {
                return Err("Use limit and itemOffset only with links=true");
            }
            let text = if a["selectedText"] == true {
                let range = p.selected().ok_or("Select reader text first")?;
                Some(
                    text.and_then(|s| s.get(range))
                        .ok_or("Reader selection changed")?,
                )
            } else {
                text
            };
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
        if !matches!(op, "follow" | "revealLink")
            && (a.get("index").is_some() || a.get("url").is_some())
        {
            return Err("Use index and url only with follow or revealLink");
        }
        if op != "scroll" && a.get("y").is_some() {
            return Err("Use y only with scroll");
        }
        if op != "select" && (a.get("anchor").is_some() || a.get("head").is_some()) {
            return Err("Use anchor and head only with select");
        }
        if op != "find"
            && ["query", "caseSensitive", "wholeWord"]
                .iter()
                .any(|key| a.get(*key).is_some())
        {
            return Err("Use query, caseSensitive and wholeWord only with find");
        }
        match op {
            "find" | "findNext" | "findPrevious" | "selectMatch" | "closeFind" => {
                let action = match op {
                    "find" => find::Action::Open,
                    "findNext" => find::Action::Next,
                    "findPrevious" => find::Action::Previous,
                    "selectMatch" => find::Action::Select,
                    _ => find::Action::Close,
                };
                let options = if op == "find" {
                    let q = a["query"].as_str().ok_or("Pass a search query")?;
                    if q.len() > 4096 || q.contains(['\n', '\r', '\0']) {
                        return Err("Use one line up to 4096 UTF-8 bytes");
                    }
                    Some((q, a["caseSensitive"] == true, a["wholeWord"] == true))
                } else {
                    None
                };
                let owner = cx.weak_entity();
                let lang = self.appearance.language;
                let page = &mut self.web.items[i];
                if let Some(host) = page.host {
                    host.update(cx, |_, window, cx| {
                        page.find_action(action, options, owner, lang, window, cx)
                    })
                    .map_err(|_| "Window closed")??;
                } else {
                    page.find_action(action, options, owner, lang, w, cx)?;
                }
                cx.notify();
            }
            "select" | "selectAll" => {
                let (anchor, head) = if op == "selectAll" {
                    (0, text.ok_or("Open the reader first")?.len())
                } else {
                    (
                        a["anchor"].as_u64().ok_or("Missing anchor")? as usize,
                        a["head"].as_u64().ok_or("Missing head")? as usize,
                    )
                };
                self.web.items[i].select(anchor, head)?;
                cx.notify();
            }
            "clearSelection" => {
                self.web.items[i].selection = Default::default();
                cx.notify();
            }
            "copy" => p.copy_selection(cx)?,
            "revealStart" | "revealEnd" => {
                p.reveal_selection(op == "revealEnd")?;
                cx.notify();
            }
            "scroll" => {
                let y = a["y"].as_u64().ok_or("Pass an absolute pixel offset")?;
                let scroll = &p.nav.scroll;
                scroll.set_offset(point(px(0.), -px(y as f32).min(scroll.max_offset().y)));
                cx.notify();
            }
            "clearLink" => self.web.items[i].reveal_link(None, cx),
            "follow" | "revealLink" => {
                let index = a["index"].as_u64().ok_or("Missing link index")? as usize;
                let link = p.nav.links.get(index).ok_or("Unknown link")?;
                if a["url"] != link.url {
                    return Err("Review the exact link URL first");
                }
                if op == "follow" {
                    self.web.items[i].follow(index, cx)?;
                } else {
                    self.web.items[i].reveal_link(Some(index), cx);
                }
            }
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
