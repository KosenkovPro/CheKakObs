use super::*;
use crate::mcp_session::check_parameters;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

impl Desk {
    fn mcp_pdf_state(&self, cx: &App) -> Reply {
        let pdf = &self.pdf;
        let t = pdf.active.as_ref().ok_or("PDF closed")?;
        let cache = pdf.cache.get(&key(t));
        let page = pdf.get(t);
        Ok(
            json!({"path":t.path,"page":t.page,"pages":page.map(|p|p.count),
            "loading":cache.is_none(),"error":cache.and_then(|c|c.result.as_ref().err()),
            "message":pdf.message,"zoomLevel":pdf.zoom,"scroll":pdf.position(),
            "sidebar":pdf.sidebar.is_some(),"annotations":pdf.browse_annotations,
            "annotationCount":page.map(|p|p.annotations.len()),"annotation":t.annotation(),
            "region":pdf.region.is_some(),"rectangle":pdf.region.as_ref().and_then(|r|r.selected()),
            "search":pdf.find.as_ref().map(|f|f.mcp_state(t.page,cx))}),
        )
    }

    pub(crate) fn mcp_pdf(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let t = self
            .pdf
            .active
            .as_ref()
            .filter(|t| a["path"] == t.path)
            .ok_or("Open this PDF in its viewer first")?;
        let page = t.page;
        if name == "desktop_pdf" {
            return self.mcp_pdf_state(cx);
        }
        let stamp = self.v.pdf_stamp(&t.path);
        let stale = self
            .pdf
            .cache
            .get(&key(t))
            .is_some_and(|c| c.stamp != stamp)
            || self.pdf.find.as_ref().is_some_and(|f| f.stale(stamp));
        if name == "desktop_pdf_text" {
            if a["page"] != page || stale || stamp.is_none() {
                return Err("PDF page or document changed");
            }
            let text = self
                .pdf_copy(a["format"].as_str().ok_or("Missing format")?)
                .map_err(|_| "Selection or link unavailable")?;
            let start = a["offset"].as_u64().unwrap_or(0) as usize;
            let token = crate::mcp_session::digest_hex(&text);
            if (start > 0 || a.get("token").is_some()) && a["token"] != token {
                return Err("Selection changed or token missing. Read from offset zero.");
            }
            let limit = a["limit"].as_u64().unwrap_or(12000) as usize;
            let mut chars = text.chars().skip(start);
            let result = chars.by_ref().take(limit).collect::<String>();
            return Ok(
                json!({"page":page,"token":token,"text":result,"nextOffset":chars.next().map(|_|start+limit)}),
            );
        }
        let op = a["operation"].as_str().ok_or("Missing operation")?;
        check_parameters(
            a,
            match op {
                "page" => &["page"],
                "selectRegion" => &["page", "left", "top", "right", "bottom"],
                "search" => &[
                    "query",
                    "caseSensitive",
                    "wholeWords",
                    "diacritics",
                    "highlightAll",
                ],
                _ => &[],
            },
        )?;
        if self
            .pdf
            .find
            .as_ref()
            .is_some_and(|f| f.input.read(cx).is_composing())
            || !self.pdf.digits.is_empty()
            || self.picker.is_some()
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.recovery_in_progress()
        {
            return Err("Finish current input or dialog first");
        }
        if op == "close" {
            self.close_pdf(w, cx);
            return Ok(json!({"dispatched":true}));
        }
        if stale || stamp.is_none() {
            return Err("PDF changed. Refresh viewer first.");
        }
        let count = self.pdf.page_count(t);
        let action = match op {
            "page" => {
                let number = a["page"].as_u64().ok_or("Specify page")? as u32;
                if !count.is_some_and(|n| number <= n) {
                    return Err("Page unavailable. Wait for rendering or check page number.");
                }
                self.pdf.digits = number.to_string();
                "enter"
            }
            "previous" => "left",
            "next" if count.is_some() => "right",
            "first" => "home",
            "last" if count.is_some() => "end",
            "zoomIn" => "+",
            "zoomOut" => "-",
            "fit" => "0",
            "sidebar" => "sidebar",
            "annotations" => "annotations",
            "previousMark" | "nextMark" => {
                if !self.pdf.get(t).is_some_and(|p| !p.annotations.is_empty()) {
                    return Err("No annotations on rendered page");
                }
                if op == "previousMark" {
                    "previous-mark"
                } else {
                    "next-mark"
                }
            }
            "region" => "region",
            "selectRegion" => {
                let coord = |k: &str| {
                    a[k].as_u64()
                        .and_then(|n| u16::try_from(n).ok())
                        .ok_or("Specify all four coordinates")
                };
                let rect = [
                    coord("left")?,
                    coord("top")?,
                    coord("right")?,
                    coord("bottom")?,
                ];
                if a["page"] != page || count.is_none() || rect[0] >= rect[2] || rect[1] >= rect[3]
                {
                    return Err("Invalid rectangle or page");
                }
                self.pdf.find = None;
                self.pdf.region = Some(region::Region::from_rect(rect));
                self.pdf.message.clear();
                self.view_focus.focus(w, cx);
                cx.notify();
                return self.mcp_pdf_state(cx);
            }
            "search" => {
                let query = a["query"].as_str().ok_or("Specify query")?;
                self.mcp_pdf_search(query, a, w, cx);
                return self.mcp_pdf_state(cx);
            }
            "nextHit" | "previousHit" => {
                if !self
                    .pdf
                    .find
                    .as_ref()
                    .is_some_and(|f| !f.pending && !f.hits.is_empty())
                {
                    return Err("Wait for search results");
                }
                if op == "nextHit" {
                    "next-hit"
                } else {
                    "prev-hit"
                }
            }
            "closeSearch" => "close-find",
            _ => return Err("Unavailable PDF action"),
        };
        self.pdf_key(action, w, cx);
        self.mcp_pdf_state(cx)
    }
}
