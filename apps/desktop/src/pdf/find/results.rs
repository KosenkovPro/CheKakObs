use super::*;
use serde_json::{Value, json};
pub(super) const ROWS: usize = 4;

struct Excerpt {
    before: String,
    matched: String,
    after: String,
    truncated: bool,
}

fn display(c: char) -> char {
    if c.is_control()
        || c.is_whitespace()
        || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
    {
        ' '
    } else {
        c
    }
}

impl Find {
    pub(in crate::pdf) fn result_command_enabled(&self, action: &str) -> bool {
        if self.pending || self.error.is_some() || self.hits.is_empty() {
            return false;
        }
        match action {
            "show-results" => !self.results_open,
            "hide-results" => self.results_open,
            "results-next" => self.results_open && self.results_start + ROWS < self.hits.len(),
            "results-previous" => self.results_open && self.results_start > 0,
            "results-current" => {
                self.results_open && self.index / ROWS * ROWS != self.results_start
            }
            _ => false,
        }
    }

    pub(in crate::pdf) fn result_command(&mut self, action: &str) {
        if !self.result_command_enabled(action) {
            return;
        }
        self.results_open = action != "hide-results";
        match action {
            "results-next" => self.results_start += ROWS,
            "results-previous" => self.results_start -= ROWS,
            "show-results" | "results-current" => self.results_start = self.index / ROWS * ROWS,
            _ => {}
        }
    }

    pub(in crate::pdf) fn hit_index(&self) -> usize {
        self.index
    }

    fn excerpt(&self, hit: &PdfHit) -> Option<Excerpt> {
        let text = &self.pages.get(hit.page.checked_sub(1)? as usize)?.text;
        let mut left = text.get(..hit.range.start)?.chars().rev();
        let before = left
            .by_ref()
            .take(40)
            .map(display)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        let mut right = text.get(hit.range.end..)?.chars();
        let after = right.by_ref().take(64).map(display).collect::<String>();
        let mut middle = text.get(hit.range.clone())?.chars();
        let matched = middle.by_ref().take(96).map(display).collect();
        Some(Excerpt {
            before: if left.next().is_some() {
                format!("…{before}")
            } else {
                before
            },
            after: if right.next().is_some() {
                format!("{after}…")
            } else {
                after
            },
            matched,
            truncated: middle.next().is_some(),
        })
    }

    pub(super) fn result_token(&self, t: &PdfTarget) -> String {
        crate::mcp_session::digest_hex(&format!(
            "{:?}/{}/{:?}/{:?}/{}/{}/{}/{}/{}/{}/{:?}/{:?}",
            t.path,
            t.page,
            self.stamp,
            self.input.entity_id(),
            self.revision,
            self.hits.len(),
            self.index,
            self.results_open,
            self.results_start,
            self.highlight_all,
            self.options,
            (&self.selected, &self.manual, &self.anchor)
        ))
    }

    pub(in crate::pdf) fn result_items(
        &self,
        t: &PdfTarget,
        a: &Value,
        cx: &App,
    ) -> chekakobs_mcp::Reply {
        if self.pending || self.error.is_some() || self.input.read(cx).is_composing() {
            return Err("Wait for PDF search");
        }
        let token = self.result_token(t);
        let offset = a["offset"].as_u64().unwrap_or_default() as usize;
        let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
        if offset > self.hits.len()
            || ((offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
                && a["token"] != token)
        {
            return Err("Refresh PDF results from offset zero");
        }
        let items=self.hits.iter().enumerate().skip(offset).take(limit).map(|(i,hit)|{
            let snippet=self.excerpt(hit).ok_or("PDF text range unavailable")?;
            Ok(json!({"index":i,"page":hit.page,"current":i==self.index,
                "before":snippet.before,"match":snippet.matched,"after":snippet.after,"matchTruncated":snippet.truncated}))
        }).collect::<Result<Vec<_>,&'static str>>()?;
        let (items, next) =
            crate::mcp_session::record_page(a, offset, self.hits.len(), items.into_iter())?;
        Ok(
            json!({"items":items,"nextOffset":next,"token":token,"total":self.hits.len(),
            "limitReached":self.hits.len()==10000,"open":self.results_open && !self.hits.is_empty(),
            "visibleOffset":self.results_start,"pageSize":ROWS}),
        )
    }
}

impl Desk {
    pub(in crate::pdf) fn pdf_result_action(
        &mut self,
        op: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let t = self.pdf.active.as_ref().ok_or("Open PDF first")?;
        let f = self.pdf.find.as_mut().ok_or("Open search first")?;
        if f.pending
            || f.hits.is_empty()
            || f.input.read(cx).is_composing()
            || a["token"] != f.result_token(t)
        {
            return Err("Read current PDF results first");
        }
        if op == "hideHits" {
            f.results_open = false;
        } else {
            let index = a["index"]
                .as_u64()
                .map(|n| n as usize)
                .filter(|i| *i < f.hits.len())
                .ok_or("Choose a result index")?;
            if op == "selectHit" {
                self.pdf_action("select-hit", Some(index), w, cx);
                return Ok(());
            }
            f.results_open = true;
            f.results_start = index / ROWS * ROWS;
        }
        cx.notify();
        Ok(())
    }
}

impl Desk {
    fn result_button(
        &self,
        f: &Find,
        id: usize,
        label: String,
        op: &'static str,
        index: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let token = self.pdf.active.as_ref().map(|t| f.result_token(t));
        let active = if op == "selectHit" {
            index == f.index
        } else {
            op == "hideHits"
        };
        let hover = self.selected();
        div()
            .id(("pdf-result", id))
            .role(Role::Button)
            .aria_label(label.clone())
            .tab_index(0)
            .cursor_pointer()
            .rounded_sm()
            .px_2()
            .py_0p5()
            .focus_visible(|d| d.underline())
            .when(active, |d| d.bg(hover))
            .hover(move |d| d.bg(hover))
            .when(op == "selectHit", |d| d.flex_1().min_w_0())
            .child(div().truncate().child(label))
            .on_click(cx.listener(move |s, _, w, cx| {
                let args = json!({"index":index,"token":token});
                let _ = s.pdf_result_action(op, &args, w, cx);
            }))
    }

    pub(super) fn pdf_results_toggle(&self, f: &Find, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let (op, label) = if f.results_open {
            ("hideHits", lang.text("Скрыть список", "Hide results"))
        } else {
            ("showHits", lang.text("Результаты", "Results"))
        };
        self.result_button(f, 0, label.to_owned(), op, f.index, cx)
    }

    pub(super) fn pdf_results_panel(&self, f: &Find, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let start = f.results_start;
        let end = (start + ROWS).min(f.hits.len());
        let mut nav = div().flex().gap_1().items_center().text_xs().child(format!(
            "{}–{} / {}{}",
            start + 1,
            end,
            f.hits.len(),
            if f.hits.len() == 10000 { "+" } else { "" }
        ));
        if start > 0 {
            nav = nav.child(self.result_button(
                f,
                1,
                lang.text("‹ Назад", "‹ Previous").into(),
                "showHits",
                start - 1,
                cx,
            ));
        }
        if end < f.hits.len() {
            nav = nav.child(self.result_button(
                f,
                2,
                lang.text("Далее ›", "Next ›").into(),
                "showHits",
                end,
                cx,
            ));
        }
        if !(start..end).contains(&f.index) {
            nav = nav.child(self.result_button(
                f,
                3,
                lang.text("К текущему", "Show current").into(),
                "showHits",
                f.index,
                cx,
            ));
        }
        let mut panel = div().px_3().pb_1().text_sm().child(nav);
        for (i, hit) in f.hits.iter().enumerate().take(end).skip(start) {
            let Some(snippet) = f.excerpt(hit) else {
                continue;
            };
            let text = format!(
                "{} {}   {}‹{}{}›{}",
                lang.text("Стр.", "p."),
                hit.page,
                snippet.before,
                snippet.matched,
                if snippet.truncated { "…" } else { "" },
                snippet.after
            );
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .child(self.result_button(f, 10 + i, text, "selectHit", i, cx)),
            );
        }
        panel
    }
}
