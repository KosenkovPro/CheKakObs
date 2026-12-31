//! CheKakObs: hold the source byte of the top text row across a sequence
//! of width, font and preview changes. Media rows have no caret position,
//! so those use the progress through their enclosing source block.
use super::*;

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
            })
    }

    pub(crate) fn reflow_scroll_y(&self, height: Pixels) -> Option<f64> {
        if !self.can_follow_painted_top() || !self.reflowed(height) {
            return None;
        }
        let (row, part) = self.display_anchor(self.painted_top?.anchor)?;
        let h = f64::from(f32::from(height));
        Some(-self.list_gaps.y(row, h) - f64::from(part) / 10000. * h)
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
        if self.extras.spacer_provider().is_none()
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
