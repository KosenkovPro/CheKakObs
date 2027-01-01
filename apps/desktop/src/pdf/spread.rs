use super::*;
use vault::PdfSpread;

impl Pdf {
    pub(super) fn spread(&self) -> PdfSpread {
        self.tabs
            .iter()
            .find(|tab| tab.active)
            .map(|tab| tab.spread)
            .unwrap_or_default()
    }

    pub(super) fn partner(&self, t: &PdfTarget) -> Option<u32> {
        self.spread().partner(t.page, self.page_count(t)?)
    }

    pub(super) fn facing_page(&self, t: &PdfTarget, number: u32, cx: &Context<Desk>) -> AnyElement {
        let anchor = t.clone();
        let stamp = self.cache.get(&key(t)).and_then(|c| c.stamp);
        let mut target = PdfTarget::new(t.path.clone());
        target.page = number;
        let mut pane = div()
            .id(("pdf-facing", number as usize))
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .items_start()
            .overflow_scroll();
        if let Some(p) = self.neighbor(t, number) {
            let item = div().flex_none().relative();
            let sheet = match self.zoom {
                0 => item.size_full(),
                vault::PdfState::FIT_HEIGHT => item
                    .h_full()
                    .aspect_ratio(p.width as f32 / p.height.max(1) as f32),
                vault::PdfState::FIT_WIDTH => item
                    .w_full()
                    .aspect_ratio(p.width as f32 / p.height.max(1) as f32),
                code => {
                    let scale = Self::zoom_scale(code);
                    item.w(px(p.width as f32 * scale))
                        .h(px(p.height as f32 * scale))
                }
            };
            pane = pane.child(sheet.child(self.content(&target, true)));
        } else {
            return pane.child(format!("… {number}")).into_any_element();
        }
        pane.on_click(cx.listener(move |s, _, w, cx| {
            if s.pdf.active.as_ref() == Some(&anchor)
                && s.pdf.partner(&anchor) == Some(number)
                && stamp.is_some()
                && s.pdf.cache.get(&key(&target)).and_then(|c| c.stamp) == stamp
                && s.v.pdf_stamp(&anchor.path) == stamp
            {
                s.goto_pdf_page(number, w, cx);
            }
        }))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cover_and_unpaired_final_sheet() {
        use PdfSpread::*;
        assert_eq!(Even.partner(1, 5), None);
        assert_eq!(Even.turn(1, 5, false), Some(2));
        assert_eq!(Even.turn(3, 5, true), Some(1));
        assert_eq!(Even.partner(2, 5), Some(3));
        assert_eq!(Odd.partner(2, 5), Some(1));
        assert_eq!(Odd.partner(5, 5), None);
        assert_eq!(Odd.turn(5, 5, true), Some(3));
        assert_eq!(Odd.turn(4, 5, false), Some(5));
        assert_eq!(Odd.turn(5, 5, false), None);
        assert_eq!(Single.turn(3, 5, true), Some(2));
    }
}
