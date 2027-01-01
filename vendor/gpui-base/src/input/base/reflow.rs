//! CheKakObs: hold the source byte of the top text row across a sequence
//! of width, font and preview changes. Media rows have no caret position,
//! so those use the progress through their enclosing source block.
use super::*;

/// The source line occupies three consecutive bands. Reserved media rows use
/// the editor baseline even when the text between them is a scaled heading.
/// Keep computations local to the block to avoid rounding large scroll offsets.
pub(super) struct BlockRows {
    pub text: Range<usize>,
    pub all: Range<usize>,
    pub ratio: f64,
}

impl BlockRows {
    fn height(&self) -> f64 {
        (self.all.len() - self.text.len()) as f64 + self.text.len() as f64 * self.ratio
    }

    pub(super) fn position(&self, fraction: u16) -> (usize, u16) {
        let y = f64::from(fraction) * self.height() / 10000.;
        let above = (self.text.start - self.all.start) as f64;
        let bottom = above + self.text.len() as f64 * self.ratio;
        let (first, rows) = if y < above {
            (self.all.start, y)
        } else if y < bottom {
            (self.text.start, (y - above) / self.ratio)
        } else {
            (self.text.end, y - bottom)
        };
        let units = (rows * 10000.).round() as usize;
        let row = first + units / 10000;
        if row >= self.all.end {
            (self.all.end - 1, 9999)
        } else {
            (row, (units % 10000) as u16)
        }
    }

    pub(super) fn fraction(&self, row: usize, part: u16) -> Option<u16> {
        if !self.all.contains(&row) {
            return None;
        }
        let text_before = row.clamp(self.text.start, self.text.end) - self.text.start;
        let reserved_before = row - self.all.start - text_before;
        let scale = if self.text.contains(&row) {
            self.ratio
        } else {
            1.
        };
        let y = reserved_before as f64
            + text_before as f64 * self.ratio
            + f64::from(part) / 10000. * scale;
        Some((y * 10000. / self.height()).round().clamp(0., 9999.) as u16)
    }
}

#[derive(Clone, Copy)]
pub(super) struct PaintedTop {
    revision: u64,
    geometry: usize,
    y: f64,
    anchor: (usize, u16, bool),
}

impl<M: InputModeKind> InputBaseState<M> {
    pub(super) fn can_follow_painted_top(&self) -> bool {
        self.painted_top.is_some_and(|top| {
            top.revision == self.document_revision
                && top.y == self.scroll_y_f64()
                && self.deferred_scroll_offset.is_none()
                && self.deferred_scroll_y_f64.is_none()
                && self.last_selected_range == Some(*self.active_selection())
                && !self.is_composing()
                && !self.auto_scroll.is_active()
        })
    }

    fn reflowed(&self, height: Pixels) -> bool {
        self.painted_top
            .is_some_and(|t| t.geometry != self.display_map.version())
            || self.last_layout.as_ref().is_some_and(|old| {
                old.line_height != height
                    || old.list_gaps.step != self.list_gaps.step
                    || !Rc::ptr_eq(&old.list_gaps.rows, &self.list_gaps.rows)
                    || !Rc::ptr_eq(&old.list_gaps.heights, &self.list_gaps.heights)
            })
    }

    pub(crate) fn reflow_scroll_y(&self, height: Pixels) -> Option<f64> {
        if !self.can_follow_painted_top() || !self.reflowed(height) {
            return None;
        }
        let (row, part) = self.display_anchor(self.painted_top?.anchor)?;
        let h = f64::from(f32::from(height));
        Some(-self.list_gaps.y(row, h) - f64::from(part) / 10000. * self.list_gaps.height(row, h))
    }

    // Reusing the byte prevents slowly drifting up a long paragraph as
    // successive widths wrap its first visible character farther to the left.
    pub(crate) fn keep_painted_top(&self, height: Pixels, y: f64) -> bool {
        if !self.can_follow_painted_top() {
            return false;
        }
        let Some(top) = self.painted_top else {
            return false;
        };
        (self.reflow_scroll_y(height).unwrap_or(top.y) - y).abs() < 0.01
    }

    pub(crate) fn remember_painted_top(&mut self, keep: bool) {
        let old = self.painted_top.take();
        if (self.extras.spacer_provider().is_none()
            && self.paragraph_spacing.is_none()
            && self.heading_heights.is_none()
            && self.list_spacing.is_none())
            || self.is_composing()
            || self.auto_scroll.is_active()
        {
            return;
        }
        let y = self.scroll_y_f64();
        if !y.is_finite() || y >= 0. {
            return;
        }
        let anchor = if let Some(top) = old.filter(|_| keep) {
            top.anchor
        } else {
            let (anchor, block) = self.saved_viewport_anchor();
            let Some((at, part)) = anchor else { return };
            (at, part, block)
        };
        self.painted_top = Some(PaintedTop {
            revision: self.document_revision,
            geometry: self.display_map.version(),
            y,
            anchor,
        });
    }
}
