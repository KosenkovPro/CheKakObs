use super::*;
use crate::mcp_session::{digest_hex, record_page};

const STALE: &str = "PDF annotations changed. Refresh desktop_pdf.";
const WAIT: &str = "Open annotations and wait for annotationState.ready";

impl Desk {
    pub(super) fn pdf_marks_state(&self, t: &PdfTarget) -> Value {
        let pdf = &self.pdf;
        if !pdf.browse_annotations {
            return Value::Null;
        }
        let Some(cached) = pdf.cache.get(&key(t)).filter(|c| c.requested_geometry) else {
            return json!({"ready":false,"loading":true});
        };
        let Some(page) = cached
            .result
            .as_ref()
            .ok()
            .filter(|p| p.annotation_digest.is_some())
        else {
            return json!({"ready":false,"loading":false});
        };
        let current = t
            .annotation()
            .and_then(|id| page.annotations.iter().position(|a| a.id == id));
        let token = digest_hex(&format!(
            "{:?}",
            (
                &t.path,
                t.page,
                cached.stamp,
                &page.annotation_digest,
                t.annotation(),
                pdf.annotation_epoch,
                pdf.find.is_some(),
                pdf.region.is_some()
            )
        ));
        let handle = pdf.annotation_scroll.0.borrow().base_handle.clone();
        let height = f32::from(handle.bounds().size.height);
        let total = page.annotations.len();
        let scroll =
            (total > 0 && height > 0. && pdf.annotation_page.get() == Some(t.page)).then(|| {
                let max = f32::from(handle.max_offset().y).max(0.);
                let y = f32::from(-handle.offset().y).clamp(0., max);
                let row = annotations::ROW;
                let start = (y / row).floor() as usize;
                let end = (((y + height) / row).ceil() as usize).min(total);
                json!({"y":y,"height":height,"max":max,"visibleRange":[start.min(end),end],
                "token":digest_hex(&format!("{token}/{y}/{height}/{max}"))})
            });
        json!({"ready":true,"loading":false,"token":token,"total":total,"currentIndex":current,"scroll":scroll})
    }

    pub(super) fn pdf_marks_items(&self, t: &PdfTarget, a: &Value) -> Reply {
        let state = self.pdf_marks_state(t);
        if state["ready"] != true {
            return Err(WAIT);
        }
        let page = self.pdf.get(t).ok_or(STALE)?;
        let total = page.annotations.len();
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
        if offset > total
            || ((offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
                && a["token"] != state["token"])
        {
            return Err(STALE);
        }
        let (items, next) = record_page(
            a,
            offset,
            total,
            (offset..total.min(offset + limit)).map(|i| {
                let mark = &page.annotations[i];
                json!({"index":i,"id":mark.id,"kind":mark.kind,"commentPreview":mark.comment,
            "bounds":mark.bounds,"lines":mark.lines,"color":mark.color.map(|v|format!("#{v:06x}")),
            "current":t.annotation()==Some(mark.id.as_str())})
            }),
        )?;
        Ok(
            json!({"path":t.path,"page":t.page,"annotationState":state,"items":items,"nextOffset":next}),
        )
    }

    pub(super) fn pdf_mark_op(
        &mut self,
        op: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let t = self.pdf.active.as_ref().ok_or(STALE)?;
        let state = self.pdf_marks_state(t);
        if state["ready"] != true || a["page"] != t.page {
            return Err(STALE);
        }
        if op == "scrollMarks" {
            if !state["scroll"]["token"].is_string() || state["scroll"]["token"] != a["token"] {
                return Err(STALE);
            }
            let y = a["y"]
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 0.)
                .ok_or("Supply nonnegative y")?;
            let scroll = self.pdf.annotation_scroll.0.borrow().base_handle.clone();
            scroll.set_offset(point(
                px(0.),
                -px(y as f32).min(scroll.max_offset().y.max(px(0.))),
            ));
        } else {
            if state["token"] != a["token"] {
                return Err(STALE);
            }
            let i = a["index"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("Specify annotation index")?;
            let mark = self
                .pdf
                .get(t)
                .and_then(|p| p.annotations.get(i))
                .ok_or("Annotation index out of range")?;
            if op == "selectMark" {
                let id = mark.id.clone();
                self.select_pdf_mark(&id, true, w, cx).map_err(|_| STALE)?;
            } else {
                self.pdf
                    .annotation_scroll
                    .scroll_to_item(i, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
        self.mcp_pdf_state(cx)
    }
}
