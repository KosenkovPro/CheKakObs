use super::*;
mod marks;
mod sidebar;
use crate::mcp_session::check_parameters;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

impl Desk {
    fn pdf_export_text(
        &self,
        path: &str,
        page: u32,
        format: &str,
    ) -> Result<(std::borrow::Cow<'_, str>, String), &'static str> {
        if format == "page-text" {
            let (text, token) = self
                .pdf
                .find
                .as_ref()
                .ok_or("Open textLayer first")?
                .page_text(path, page)?;
            return Ok((std::borrow::Cow::Borrowed(text), token));
        }
        if !matches!(
            format,
            "copy-text"
                | "quote"
                | "copy"
                | "page-uri"
                | "selection-uri"
                | "region-uri"
                | "annotation-uri"
                | "area"
                | "annotation-link"
                | "selection-link"
                | "selection-embed"
                | "region-link"
                | "region-embed"
        ) {
            return Err("Unknown PDF text format");
        }
        let text = self
            .pdf_copy(format)
            .map_err(|_| "Selection or link unavailable")?;
        let token = crate::mcp_session::digest_hex(&format!("{path}\0{page}\0{format}\0{text}"));
        Ok((std::borrow::Cow::Owned(text), token))
    }
}

impl Pdf {
    pub(crate) fn view_summary(&self, path: &str, pane: Option<&vault::PdfState>) -> Option<Value> {
        if pane.is_none()
            && let Some(t) = self.active.as_ref().filter(|t| t.path == path)
        {
            return Some(
                json!({"page":t.page,"spread":self.spread(),"facingPage":self.partner(t),"continuous":self.continuous(),"fitWidth":self.zoom==vault::PdfState::FIT_WIDTH,"fitHeight":self.zoom==vault::PdfState::FIT_HEIGHT,"zoomLevel":(self.zoom<=5).then_some(self.zoom),"zoomPercent":vault::PdfState::zoom_percent(self.zoom),"scroll":self.position(),
                "hasRegion":self.region.as_ref().and_then(|r|r.selected()).is_some(),
                "textSelectionPage":self.find.as_ref().and_then(|f| f.manual.as_ref()).map(|s|s.page()),
                "linkSelectionPage":t.selection.map(|s|s.0),"activeViewer":true}),
            );
        }
        let tab = pane.or_else(|| self.tabs.iter().find(|t| t.path == path))?;
        let cache = self.cache.get(&(path.to_owned(), tab.page, false));
        let stamp = cache.and_then(|c| c.stamp);
        let saved = tab
            .text_selection
            .as_ref()
            .filter(|s| cache.is_none() || s.matches(stamp));
        let preview = if let Some(selection) = saved.filter(|s| s.page() == tab.page) {
            cache.map(|c| {
                c.result
                    .as_ref()
                    .ok()
                    .and_then(|p| p.preview_text.as_ref())
                    .is_some_and(|layer| {
                        !layer
                            .highlight(Highlight::Manual(selection.clone()), tab.page, stamp)
                            .is_empty()
                    })
            })
        } else {
            None
        };
        Some(
            json!({"page":tab.page,"spread":tab.spread,"continuous":tab.continuous,"fitWidth":tab.zoom==vault::PdfState::FIT_WIDTH,"fitHeight":tab.zoom==vault::PdfState::FIT_HEIGHT,"zoomLevel":(tab.zoom<=5).then_some(tab.zoom),"zoomPercent":vault::PdfState::zoom_percent(tab.zoom),"scroll":tab.scroll,
            "hasRegion":tab.region.as_ref().is_some_and(|r|cache.is_none()||r.restore(stamp).is_some()),
            "textSelectionPage":saved.map(|s|s.page()),"selectionPreviewAvailable":preview,
            "linkSelectionPage":tab.target(stamp).selection.map(|s|s.0),"activeViewer":false}),
        )
    }
}

impl Desk {
    fn pdf_viewport(&self, t: &PdfTarget) -> Option<Value> {
        let pdf = &self.pdf;
        let cached = pdf.cache.get(&key(t))?;
        let p = cached.result.as_ref().ok()?;
        let (view, sheet) = pdf.measured_page(t)?;
        let width_mode = pdf.zoom == vault::PdfState::FIT_WIDTH;
        let max = pdf.page_limits(t);
        let delta = pdf.scroll.offset();
        let (sheets, visible) = pdf.visible_sheets(t);
        let mut data = json!({
            "canGoBack":pdf.history_available(false), "canGoForward":pdf.history_available(true),
            "spread":pdf.spread(),"facingPage":pdf.partner(t),"continuous":pdf.continuous(), "visiblePages":sheets, "visiblePageRect":visible, "contentBounds":p.content_bounds,
            "size":[f32::from(view.width),f32::from(view.height)],
            "offset":[-f32::from(delta.x),-f32::from(delta.y)],
            "max":[f32::from(max.x),f32::from(max.y)],
            "fit":pdf.zoom==0, "fitWidth":width_mode, "fitHeight":pdf.zoom==vault::PdfState::FIT_HEIGHT,
            "rasterPercent":if width_mode || pdf.zoom==vault::PdfState::FIT_HEIGHT { Some(f32::from(sheet.width)*100./p.width.max(1) as f32) }
                else { vault::PdfState::zoom_percent(pdf.zoom).map(|p|p as f32) }
        });
        data["token"] = json!(crate::mcp_session::digest_hex(&format!(
            "{:?}",
            (
                &t.path,
                t.page,
                cached.stamp,
                pdf.zoom,
                pdf.history_epoch,
                &data
            )
        )));
        Some(data)
    }

    fn mcp_pdf_state(&self, cx: &App) -> Reply {
        let pdf = &self.pdf;
        let t = pdf.active.as_ref().ok_or("PDF closed")?;
        let cache = pdf.cache.get(&key(t));
        let page = pdf.get(t);
        let commands = hotkeys::COMMANDS
            .iter()
            .filter_map(|command| {
                let cmd = command.action();
                if !matches!(cmd, Cmd::Pdf(_) | Cmd::FindInNote(false)) || !self.enabled(&cmd) {
                    return None;
                }
                Some(json!({"id":command.id,"clipboardFormat":cmd.pdf_clipboard_format()}))
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"renderer":pdf_renderer(),"commands":commands,"path":t.path,"page":t.page,"pages":page.map(|p|p.count),
            "adaptToTheme":self.appearance.pdf_adapt_theme,"darkened":page.map(|p|p.darkened),
            "loading":cache.is_none(),"error":cache.and_then(|c|c.result.as_ref().err()),
            "viewport":self.pdf_viewport(t),"revealingAnnotation":pdf.reveal_mark.get(),"editingPage":pdf.entry.as_ref().is_some_and(|e| !e.zoom),
            "editingZoom":pdf.entry.as_ref().is_some_and(|e| e.zoom),
            "entryToken":pdf.entry.as_ref().filter(|e| !e.composing(cx)).map(|e|e.token(cx)),
            "message":pdf.message,"spread":pdf.spread(),"facingPage":pdf.partner(t),"continuous":pdf.continuous(),"fitWidth":pdf.zoom==vault::PdfState::FIT_WIDTH,"fitHeight":pdf.zoom==vault::PdfState::FIT_HEIGHT,"zoomLevel":(pdf.zoom<=5).then_some(pdf.zoom),"zoomPercent":vault::PdfState::zoom_percent(pdf.zoom),"scroll":pdf.position(),
            "sidebarState":self.pdf_sidebar_state(t),
            "sidebar":pdf.sidebar.is_some(),"annotations":pdf.browse_annotations,
            "annotationState":self.pdf_marks_state(t),
            "annotationCount":page.map(|p|p.annotations.len()),"annotation":t.annotation(),
            "linkTarget":{"area":t.area,"selection":t.selection,"annotation":t.annotation,
                "color":t.color,"width":t.width,"height":t.height},
            "region":pdf.region.is_some(),"rectangle":pdf.region.as_ref().and_then(|r|r.selected()),
            "linkedRectangle":pdf.linked_region(t),
            "quoteTarget":pdf.quote_target(t).map(|(kind,_)|kind),
            "search":pdf.find.as_ref().map(|f|f.mcp_state(t,cx))}),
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
        if name == "desktop_pdf" && a.get("part").is_none() {
            return self.mcp_pdf_state(cx);
        }
        let stamp = self.v.pdf_stamp(&t.path);
        let stale = self
            .pdf
            .cache
            .get(&key(t))
            .is_some_and(|c| c.stamp != stamp)
            || self.pdf.find.as_ref().is_some_and(|f| f.stale(stamp));
        if name == "desktop_pdf" {
            if stale || stamp.is_none() {
                return Err("PDF changed. Refresh viewer first.");
            }
            return match a["part"].as_str() {
                Some("sidebar") => self.pdf_sidebar_items(t, a, stamp),
                Some("annotations" | "links") => self.pdf_marks_items(t, a),
                Some("results") => self
                    .pdf
                    .find
                    .as_ref()
                    .ok_or("Open search first")?
                    .result_items(t, a, cx),
                _ => Err("Unknown PDF part"),
            };
        }
        if name == "desktop_pdf_text" {
            if a["page"] != page || stale || stamp.is_none() {
                return Err("PDF page or document changed");
            }
            let format = a["format"].as_str().ok_or("Missing format")?;
            let (text, token) = self.pdf_export_text(&t.path, page, format)?;
            let start = a["offset"].as_u64().unwrap_or(0) as usize;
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
                "submitEntry" => &["page", "zoomPercent"],
                "cancelEntry" => &[],
                "copyClipboard" => &["page", "token", "format", "overwriteClipboard"],
                "selectHit" | "showHits" => &["index", "token"],
                "hideHits" => &["token"],
                "selectMark" | "revealMark" | "followLink" => &["page", "index", "token"],
                "scrollMarks" => &["page", "token", "y"],
                "scrollSidebar" => &["token", "y"],
                "setSidebar" => &["token", "mode"],
                "foldAllSections" => &["token", "collapsed"],
                "foldSection" => &["token", "collapsed", "index"],
                "revealSidebarItem" | "openSidebarItem" | "sidebarLink" => &["token", "index"],
                "lineUp" | "lineDown" | "screenUp" | "screenDown" | "historyBack"
                | "historyForward" => &["page", "token"],
                "scroll" => &["page", "token", "x", "y"],
                "setZoom" => &[
                    "page",
                    "token",
                    "zoomLevel",
                    "zoomPercent",
                    "anchorX",
                    "anchorY",
                ],
                "page" | "revealSelection" | "clearSelection" => &["page"],
                "selectRegion" => &["page", "left", "top", "right", "bottom"],
                "selectText" => &["page", "start", "end"],
                "setSearchOptions" => &[
                    "token",
                    "caseSensitive",
                    "wholeWords",
                    "diacritics",
                    "highlightAll",
                    "expanded",
                ],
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
            || (self.pdf.entry.is_some() && !matches!(op, "submitEntry" | "cancelEntry"))
            || self.picker.is_some()
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.recovery_in_progress()
        {
            return Err("Finish current input or dialog first");
        }
        if matches!(op, "submitEntry" | "cancelEntry") {
            let entry = self
                .pdf
                .entry
                .as_ref()
                .filter(|e| !e.composing(cx) && a["token"] == e.token(cx))
                .ok_or("PDF input changed. Read desktop_pdf for a fresh entryToken.")?;
            if op == "cancelEntry" {
                self.dismiss_pdf_entry(w, cx);
            } else if stale || stamp.is_none() {
                return Err("PDF changed. Refresh viewer first.");
            } else if entry.zoom {
                check_parameters(a, &["zoomPercent"])?;
                let code = a["zoomPercent"]
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .and_then(vault::PdfState::zoom_code)
                    .ok_or("Expected integer zoomPercent from 25 to 400")?;
                self.pdf.set_zoom(code);
                self.dismiss_pdf_entry(w, cx);
            } else {
                check_parameters(a, &["page"])?;
                let target = a["page"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| {
                        self.pdf
                            .page_count(t)
                            .is_some_and(|max| (1..=max).contains(n))
                    })
                    .ok_or("Expected a valid one-based PDF page")?;
                self.goto_pdf_page(target, w, cx);
            }
            return self.mcp_pdf_state(cx);
        }
        if op == "close" {
            self.close_pdf(w, cx);
            return Ok(json!({"dispatched":true}));
        }
        if stale || stamp.is_none() {
            return Err("PDF changed. Refresh viewer first.");
        }
        if op == "setSearchOptions" {
            self.set_pdf_search_options(a, cx)?;
            return self.mcp_pdf_state(cx);
        }
        if matches!(op, "selectHit" | "showHits" | "hideHits") {
            self.pdf_result_action(op, a, w, cx)?;
            return self.mcp_pdf_state(cx);
        }
        if op == "copyClipboard" {
            if a["page"] != page || a["overwriteClipboard"] != true {
                return Err("Confirm overwriteClipboard and the current PDF page");
            }
            let format = a["format"].as_str().ok_or("Missing format")?;
            let (text, token) = self.pdf_export_text(&t.path, page, format)?;
            if a["token"] != token || text.is_empty() || text.contains('\0') {
                return Err("Read a fresh non-empty desktop_pdf_text result first");
            }
            let bytes = text.len();
            cx.write_to_clipboard(ClipboardItem::new_string(text.into_owned()));
            return Ok(json!({"copied":true,"bytes":bytes,"page":page,"format":format}));
        }
        if matches!(
            op,
            "selectMark" | "revealMark" | "followLink" | "scrollMarks"
        ) {
            return self.pdf_mark_op(op, a, w, cx);
        }
        if matches!(
            op,
            "setSidebar"
                | "scrollSidebar"
                | "foldSection"
                | "foldAllSections"
                | "revealSidebarItem"
                | "openSidebarItem"
                | "sidebarLink"
        ) {
            return self.pdf_sidebar_op(op, a, stamp, w, cx);
        }
        let count = self.pdf.page_count(t);
        if matches!(
            op,
            "scroll"
                | "setZoom"
                | "lineUp"
                | "lineDown"
                | "screenUp"
                | "screenDown"
                | "historyBack"
                | "historyForward"
        ) {
            let view = self.pdf_viewport(t).ok_or("Wait for PDF layout")?;
            if a["page"] != page || a["token"] != view["token"] {
                return Err("PDF viewport changed. Read desktop_pdf again.");
            }
            if matches!(op, "historyBack" | "historyForward") {
                let forward = op == "historyForward";
                if !self.pdf.history_available(forward) {
                    return Err("PDF history unavailable");
                }
                self.pdf_history_step(forward, w, cx);
                return self.mcp_pdf_state(cx);
            }
            let reading = match op {
                "lineUp" => Some("up"),
                "lineDown" => Some("down"),
                "screenUp" => Some("pageup"),
                "screenDown" => Some("pagedown"),
                _ => None,
            };
            if let Some(key) = reading {
                self.pdf_key(key, w, cx);
                return self.mcp_pdf_state(cx);
            }
            if op == "setZoom" {
                let code = match (a.get("zoomLevel"), a.get("zoomPercent")) {
                    (Some(level), None) => level
                        .as_u64()
                        .filter(|n| *n <= 5)
                        .ok_or("Invalid zoom level")?
                        as i32,
                    (None, Some(percent)) => percent
                        .as_i64()
                        .and_then(|n| i32::try_from(n).ok())
                        .and_then(vault::PdfState::zoom_code)
                        .ok_or("Expected integer zoomPercent from 25 to 400")?,
                    _ => return Err("Supply exactly one of zoomLevel or zoomPercent"),
                };
                match (a.get("anchorX"), a.get("anchorY")) {
                    (None, None) => self.pdf.set_zoom(code),
                    (Some(x), Some(y)) => {
                        let coordinate = |n: &Value| {
                            n.as_f64()
                                .filter(|v| v.is_finite() && *v >= 0.)
                                .map(|v| px(v as f32))
                                .ok_or("Invalid zoom anchor")
                        };
                        self.pdf
                            .zoom_at(code, point(coordinate(x)?, coordinate(y)?))?;
                        self.pdf.zoom_remainder = 0.;
                    }
                    _ => return Err("Supply both anchorX and anchorY"),
                }
            } else {
                let max = self.pdf.page_limits(t);
                let axis = |key: &str, limit: Pixels| {
                    a[key]
                        .as_f64()
                        .filter(|v| v.is_finite() && *v >= 0.)
                        .map(|v| -px(v as f32).min(limit.max(px(0.))))
                        .ok_or("Supply nonnegative x and y")
                };
                self.pdf
                    .scroll
                    .set_offset(point(axis("x", max.x)?, axis("y", max.y)?));
            }
            cx.notify();
            return self.mcp_pdf_state(cx);
        }
        let action = match op {
            "page" => {
                let number = a["page"]
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or("Specify page")?;
                if !count.is_some_and(|n| (1..=n).contains(&number)) {
                    return Err("Page unavailable. Wait for rendering or check page number.");
                }
                self.goto_pdf_page(number, w, cx);
                return self.mcp_pdf_state(cx);
            }
            "previous" => "left",
            "next" if count.is_some() => "right",
            "first" => "home",
            "last" if count.is_some() => "end",
            "zoomIn" => "+",
            "zoomOut" => "-",
            "fit" => "0",
            "fitWidth" => "fit-width",
            "fitHeight" => "fit-height",
            "twoPageOdd" => "spread-odd",
            "twoPageEven" => "spread-even",
            "singlePage" => "spread-single",
            "continuous" => {
                if self.pdf.continuous() {
                    return self.mcp_pdf_state(cx);
                }
                "continuous"
            }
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
            "textLayer" => {
                self.find_pdf(w, cx);
                cx.notify();
                return self.mcp_pdf_state(cx);
            }
            "selectText" => {
                if a["page"] != page {
                    return Err("PDF page changed");
                }
                let index = |name: &str| {
                    a[name]
                        .as_u64()
                        .and_then(|v| usize::try_from(v).ok())
                        .ok_or("Specify start and end")
                };
                let f = self.pdf.find.as_mut().ok_or("Open textLayer first")?;
                f.select_text(
                    &t.path,
                    page,
                    a["token"].as_str().ok_or("Missing page token")?,
                    index("start")?,
                    index("end")?,
                )?;
                self.pdf.message.clear();
                self.view_focus.focus(w, cx);
                cx.notify();
                return self.mcp_pdf_state(cx);
            }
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
            "revealSelection" | "clearSelection" => {
                let selected = self.pdf.find.as_ref().and_then(|f| f.selection_page());
                if selected.is_none() || a["page"] != page {
                    return Err("Refresh desktop_pdf and check search.selectionPage");
                }
                if op == "revealSelection" {
                    "reveal-selection"
                } else {
                    "clear-selection"
                }
            }
            "closeSearch" => "close-find",
            _ => return Err("Unavailable PDF action"),
        };
        self.pdf_key(action, w, cx);
        self.mcp_pdf_state(cx)
    }
}
