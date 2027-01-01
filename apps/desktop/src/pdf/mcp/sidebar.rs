use super::*;
use crate::mcp_session::{digest_hex, record_page};

const STALE: &str = "PDF sidebar changed. Refresh desktop_pdf.";
const INVALID: &str = "Unavailable PDF sidebar item or action";

impl thumbnails::Sidebar {
    fn measured_scroll(&self) -> Option<(ScrollHandle, f32)> {
        let (scroll, height) = match &self.outline {
            Some(o) if !o.loading && !o.visible.is_empty() && o.viewport.get().is_some() => {
                (&o.scroll, 32.)
            }
            None if self.row_height.get() > 0.
                && self.restore.get().is_none()
                && !self.visible.is_empty() =>
            {
                (&self.scroll, self.row_height.get())
            }
            _ => return None,
        };
        let handle = scroll.0.borrow().base_handle.clone();
        (handle.bounds().size.height > px(0.)).then_some((handle, height))
    }

    fn scroll_data(&self, token: &str) -> Option<Value> {
        let (scroll, row) = self.measured_scroll()?;
        let height = f32::from(scroll.bounds().size.height);
        let max = f32::from(scroll.max_offset().y).max(0.);
        let y = f32::from(-scroll.offset().y).clamp(0., max);
        let stamp = digest_hex(&format!("{token}/{height}/{row}/{max}/{y}"));
        Some(json!({"token":stamp,"y":y,"height":height,"rowHeight":row,"max":max}))
    }
}

impl Desk {
    pub(super) fn pdf_sidebar_state(&self, t: &PdfTarget) -> Value {
        let pdf = &self.pdf;
        let side = pdf.sidebar.as_ref();
        let outline = side.and_then(|s| s.outline.as_ref());
        let count = side.map_or(0, |s| s.count);
        let mode = if outline.is_some() {
            "outline"
        } else if side.is_some() {
            "thumbnails"
        } else {
            "closed"
        };
        let total = outline.map_or(count as usize, |o| o.entries.len());
        let stamp = pdf.cache.get(&key(t)).and_then(|c| c.stamp);
        // Scrolling and raster completion change visibility, not row identity.
        let token = digest_hex(&format!(
            "{:?}",
            (
                pdf.sidebar_epoch,
                &t.path,
                t.page,
                stamp,
                mode,
                count,
                outline.map(|o| (o.stamp, o.loading, o.current, o.entries.len(), &o.collapsed))
            )
        ));
        let range = match outline {
            Some(o) => o.viewport.get(),
            None => side
                .filter(|s| !s.visible.is_empty())
                .map(|s| [s.visible.start, s.visible.end.min(count as usize)]),
        };
        let scroll = side.and_then(|s| s.scroll_data(&token));
        let remembered = pdf.sidebar_snapshot().map(|saved|json!({
            "mode":if saved.outline {"outline"}else{"thumbnails"},
            "sections":saved.sections,"thumbnails":saved.thumbnails,"collapsedCount":saved.collapsed.len()
        }));
        json!({"mode":mode,"token":token,"scroll":scroll,"remembered":remembered,"total":total,"rows":outline.map_or(total,|o|o.visible.len()),
            "loading":outline.map_or(side.is_some() && count==0 && !pdf.cache.contains_key(&key(t)),|o|o.loading),
            "message":outline.map(|o|o.message.as_str()),"visibleRange":range,
            "currentIndex":outline.map_or_else(|| (t.page>0 && t.page<=count).then(||t.page-1).map(|p|p as usize),|o|o.current)})
    }

    pub(super) fn pdf_sidebar_items(&self, t: &PdfTarget, a: &Value, stamp: Stamp) -> Reply {
        let side = self
            .pdf
            .sidebar
            .as_ref()
            .ok_or("Open the PDF sidebar first")?;
        let state = self.pdf_sidebar_state(t);
        if side.outline.as_ref().is_some_and(|o| o.stale(stamp))
            || self
                .pdf
                .sidebar_memory
                .as_ref()
                .is_some_and(|saved| !saved.matches(stamp))
        {
            return Err(STALE);
        }
        let total = state["total"].as_u64().unwrap_or(0) as usize;
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
        if offset > total
            || ((offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
                && a["token"] != state["token"])
        {
            return Err(STALE);
        }
        let (items,next)=record_page(a,offset,total,(offset..total.min(offset+limit)).map(|i|{
            if let Some(o)=&side.outline {
                let item=&o.entries[i];
                let row=o.visible.binary_search(&i).ok();
                json!({"index":i,"title":item.title,"page":item.page,"targetView":item.view,"depth":item.depth,"row":row,
                    "branch":o.branch(i),"collapsed":o.collapsed.contains(&i),"current":Some(i)==o.current,
                    "inViewport":row.is_some_and(|r|o.viewport.get().is_some_and(|[lo,hi]|lo<=r && r<hi))})
            } else {
                let page=i as u32+1;
                let cached=self.pdf.cache.get(&(t.path.clone(),page,true)).filter(|c| c.stamp==stamp);
                json!({"index":i,"page":page,"row":i,"current":page==t.page,"inViewport":side.visible.contains(&i),
                    "rendered":cached.is_some_and(|c|c.result.is_ok()),"error":cached.and_then(|c|c.result.as_ref().err())})
            }
        }))?;
        Ok(
            json!({"path":t.path,"page":t.page,"sidebarState":state,"items":items,"nextOffset":next}),
        )
    }

    pub(super) fn pdf_sidebar_op(
        &mut self,
        op: &str,
        a: &Value,
        stamp: Stamp,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let t = self.pdf.active.as_ref().ok_or(STALE)?;
        let state = self.pdf_sidebar_state(t);
        if op != "setSidebar"
            && self
                .pdf
                .sidebar_memory
                .as_ref()
                .is_some_and(|saved| !saved.matches(stamp))
        {
            return Err(STALE);
        }
        if op == "scrollSidebar" {
            let side = self.pdf.sidebar.as_ref().ok_or(INVALID)?;
            if side.outline.as_ref().is_some_and(|o| o.stale(stamp))
                || !state["scroll"]["token"].is_string()
                || a["token"] != state["scroll"]["token"]
            {
                return Err(STALE);
            }
            let (scroll, _) = side.measured_scroll().ok_or(STALE)?;
            let y = a["y"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.)
                .ok_or(INVALID)?;
            let y = px(y as f32).min(scroll.max_offset().y.max(px(0.)));
            scroll.set_offset(point(px(0.), -y));
            cx.notify();
            return Ok(json!({"operation":op,"y":f32::from(y),"dispatched":true}));
        }
        if a["token"] != state["token"] {
            return Err(STALE);
        }
        if op == "setSidebar" {
            let mode = a["mode"]
                .as_str()
                .filter(|v| matches!(*v, "closed" | "outline" | "thumbnails"))
                .ok_or(INVALID)?;
            if self.pdf.sidebar.is_some() != (mode != "closed") {
                self.change_pdf_sidebar(Some(mode == "outline"), w, cx);
            }
            if self
                .pdf
                .sidebar
                .as_ref()
                .is_some_and(|s| s.outline.is_some() != (mode == "outline"))
            {
                self.switch_outline(w, cx);
            }
            return self.mcp_pdf_state(cx);
        }
        let side = self.pdf.sidebar.as_mut().ok_or(INVALID)?;
        let index = a["index"].as_u64().and_then(|n| usize::try_from(n).ok());
        let mut destination = None;
        let page = if let Some(o) = &mut side.outline {
            if o.loading || o.stamp.is_none() || o.stale(stamp) {
                return Err(STALE);
            }
            match op {
                "foldAllSections" | "foldSection" => {
                    let i = if op == "foldSection" {
                        Some(index.filter(|&i| i < o.entries.len()).ok_or(INVALID)?)
                    } else {
                        None
                    };
                    if !o.fold(i, a["collapsed"].as_bool().ok_or(INVALID)?) {
                        return Err(INVALID);
                    }
                    cx.notify();
                    return self.mcp_pdf_state(cx);
                }
                "revealSidebarItem" => {
                    if !o.reveal(index.ok_or(INVALID)?) {
                        return Err(INVALID);
                    }
                    cx.notify();
                    return self.mcp_pdf_state(cx);
                }
                _ => o
                    .entries
                    .get(index.ok_or(INVALID)?)
                    .and_then(|e| {
                        destination = Some((e.view, o.stamp));
                        e.page
                    })
                    .ok_or("Section has no local page")?,
            }
        } else {
            let i = index.filter(|&i| i < side.count as usize).ok_or(INVALID)?;
            if op == "revealSidebarItem" {
                side.restore.set(None);
                side.current = t.page;
                side.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                cx.notify();
                return self.mcp_pdf_state(cx);
            }
            i as u32 + 1
        };
        if page == 0 || page > side.count {
            return Err(INVALID);
        }
        match op {
            "openSidebarItem" => {
                if let Some((view, stamp)) = destination {
                    self.goto_pdf_destination(page, view, stamp, w, cx);
                } else {
                    self.goto_pdf_page(page, w, cx);
                }
            }
            "sidebarLink" => {
                let link = self
                    .pdf_page_link(&t.path, page)
                    .map_err(|_| "Cannot create an unambiguous page link")?;
                return Ok(json!({"page":page,"link":link}));
            }
            _ => return Err(INVALID),
        }
        self.mcp_pdf_state(cx)
    }
}
