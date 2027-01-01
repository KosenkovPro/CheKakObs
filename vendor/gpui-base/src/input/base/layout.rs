use std::{ops::Range, rc::Rc};

use gpui::{Bounds, Pixels, ShapedLine, TextAlign, px};

use crate::Side;

use super::{WrappingIndent, display_map::LineLayout};

#[derive(Clone, Default)]
pub(crate) struct WhitespaceIndicators {
    pub(crate) space: ShapedLine,
    pub(crate) tab: ShapedLine,
}

/// A column of the editor's gutter, ordered from the text outward with
/// `gutter_order`.
///
/// The order is the same on either [`Side`], so a gutter on the right is the
/// mirror of one on the left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GutterColumn {
    /// The fold icons.
    FoldIcons,
    /// The line numbers.
    LineNumbers,
    /// The column of the line decorations' gutter icons.
    Icons,
    /// The strip of the gutter decorations.
    Decorations,
}

impl GutterColumn {
    /// The columns in their default order, from the text outward.
    pub(crate) const DEFAULT_ORDER: [Self; 4] = [
        Self::FoldIcons,
        Self::LineNumbers,
        Self::Icons,
        Self::Decorations,
    ];

    /// Return every column once, those listed first and the rest in their
    /// default order.
    pub(super) fn order(columns: impl IntoIterator<Item = Self>) -> [Self; 4] {
        let mut order = Self::DEFAULT_ORDER;
        let mut len = 0;
        for column in columns.into_iter().chain(Self::DEFAULT_ORDER) {
            if len == order.len() {
                break;
            }
            if !order[..len].contains(&column) {
                order[len] = column;
                len += 1;
            }
        }
        order
    }
}

/// What a point of an input is over, as it was last painted.
///
/// Returned by [`hit_test`](super::InputBaseState::hit_test).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputHit {
    /// The part of the input the point is over.
    pub area: InputHitArea,
    /// The zero-based buffer row the point is beside.
    ///
    /// Over the text it is the row of the offset. In the gutter it is `None`
    /// above the first laid-out row, below the last and beside the ghost lines
    /// of an inline completion.
    pub row: Option<usize>,
    /// Whether the point is on a spacer row beside [`Self::row`] rather than on
    /// the row itself.
    pub spacer: bool,
}

/// The part of an input a point is over.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputHitArea {
    /// The text, at the byte offset a click there places the caret at.
    #[non_exhaustive]
    Text { offset: usize },
    /// The gutter, in one of its columns, or `None` in its margin or padding.
    #[non_exhaustive]
    Gutter { column: Option<GutterColumn> },
}

#[derive(Clone)]
pub(super) struct LastLayout {
    pub(super) visible_range: Range<usize>,
    pub(super) visible_buffer_lines: Vec<usize>,
    pub(super) visible_line_byte_offsets: Vec<usize>,
    pub(super) visible_top: Pixels,
    pub(super) anchor_display_row: usize,
    pub(super) visible_range_offset: Range<usize>,
    pub(super) lines: Rc<Vec<LineLayout>>,
    pub(super) line_height: Pixels,
    pub(super) wrap_width: Option<Pixels>,
    pub(super) wrapping_indent: WrappingIndent,
    pub(super) line_number_width: Pixels,
    /// Resolved gap between the text and the gutter columns for this frame.
    pub(super) gutter_gap: Pixels,
    pub(super) fold_width: Pixels,
    /// Width reserved for the column of the line decorations' gutter icons and
    /// its gap toward the line numbers, zero while no provider has gutter icons.
    /// Part of `line_number_width`.
    pub(super) gutter_icon_width: Pixels,
    /// Width reserved for the gutter decoration strip and its gap toward the
    /// line numbers, zero without a gutter decoration collection. Part of
    /// `line_number_width`.
    pub(super) gutter_decorations_width: Pixels,
    /// The buffer row that inline completion ghost lines follow, and their height.
    pub(super) ghost_lines: Option<(usize, Pixels)>,
    /// How many spacer rows stand above and below each laid-out row, in
    /// `visible_buffer_lines` order; empty when the editor has no spacers.
    pub(super) spacer_rows: Vec<(usize, usize)>,
    pub(super) list_gaps: ListGaps,
    pub(super) gutter_side: Side,
    pub(super) gutter_order: [GutterColumn; 4],
    /// The x of the text, relative to the input bounds.
    pub(super) text_origin_x: Pixels,
    /// The x of the gutter, relative to the input bounds.
    pub(super) gutter_origin_x: Pixels,
    /// The width of the text, without the gutter and the margin kept from a
    /// scrollbar on the left.
    pub(super) text_width: Pixels,
    /// Width of one space in the editor font.
    ///
    /// Past the end of a line there are no glyphs to hit-test against, so this is the
    /// step used to measure how far past the end a pointer sits.
    pub(super) space_width: Pixels,
    pub(super) cursor_bounds: Option<Bounds<Pixels>>,
    pub(super) text_align: TextAlign,
    pub(super) content_width: Pixels,
}

/// CheKakObs: pixel gaps before the first visual row of visible list items.
/// Both indices are monotone. Hidden children do not contribute any height.
#[derive(Clone, Default, Debug)]
pub(crate) struct ListGaps {
    pub version: Option<usize>,
    pub step: f64,
    pub rows: Rc<[(usize, usize)]>, // (buffer line, first display row)
    pub(super) base: Pixels,
    pub(super) heights: Rc<[HeightSpan]>,
}

#[derive(Debug)]
pub(super) struct HeightSpan {
    pub line: usize,
    pub line_end: usize,
    pub rows: Range<usize>,
    pub height: f64,
    pub prior: f64,
    pub gap: f64,
}

pub(super) struct HeadingHeights {
    pub revision: u64,
    // Buffer line, level, first physical line of this heading.
    pub lines: std::sync::Arc<[(usize, usize, bool)]>,
    pub gap: Pixels,
    pub sizes: [Option<Pixels>; 6],
}

impl ListGaps {
    pub(super) fn before(&self, row: usize) -> f64 {
        let ix = self.heights.partition_point(|span| span.rows.start < row);
        let adjustment = if ix == 0 { 0. } else {
            let span = &self.heights[ix - 1];
            let count = row.min(span.rows.end) - span.rows.start;
            span.prior + span.gap + count as f64 * (span.height - f64::from(f32::from(self.base)))
        };
        self.rows.partition_point(|&(_, r)| r < row) as f64 * self.step + adjustment
    }

    pub(super) fn offset(&self, row: usize) -> f64 {
        let heading = self.heights.binary_search_by_key(&row, |span| span.rows.start)
            .map_or(0., |i| self.heights[i].gap);
        self.before(row) + heading + if self.rows.binary_search_by_key(&row, |&(_, r)| r).is_ok() { self.step } else { 0. }
    }

    pub(super) fn height(&self, row: usize, base: f64) -> f64 {
        let ix = self.heights.partition_point(|span| span.rows.end <= row);
        self.heights.get(ix).filter(|span| span.rows.contains(&row)).map_or(base, |span| span.height)
    }

    pub(super) fn line_height(&self, line: usize, base: Pixels) -> Pixels {
        let ix = self.heights.partition_point(|span| span.line_end <= line);
        self.heights.get(ix).filter(|span| span.line <= line)
            .map_or(base, |span| px(span.height as f32))
    }

    pub(super) fn y(&self, row: usize, height: f64) -> f64 {
        row as f64 * height + self.offset(row)
    }

    pub(super) fn row_at(&self, y: f64, height: f64) -> usize {
        if self.rows.is_empty() && self.heights.is_empty() { return (y / height).floor() as usize; }
        // Choose the next text row inside a gap. Its above-spacer covers
        // the gap itself and the text starts at y(row).
        let mut lo = 0;
        let mut hi = (y / height).floor() as usize;
        // A shorter heading can put the target beyond the uniform-grid estimate.
        while hi < usize::MAX && self.y(hi, height) + self.height(hi, height) <= y {
            hi = hi.saturating_mul(2).saturating_add(1);
        }
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.y(mid, height) + self.height(mid, height) <= y { lo = mid + 1; } else { hi = mid; }
        }
        lo
    }
}

impl LastLayout {
    pub(crate) fn line(&self, row: usize) -> Option<&LineLayout> {
        let pos = self.visible_buffer_lines.binary_search(&row).ok()?;
        self.lines.get(pos)
    }

    /// The heights of the spacer rows above and below the `ix`th laid-out row.
    pub(super) fn spacers(&self, ix: usize) -> (Pixels, Pixels) {
        let (above, below) = self.spacer_rows.get(ix).copied().unwrap_or_default();
        let gap = if !self.list_gaps.rows.is_empty()
            && self.visible_buffer_lines.get(ix).is_some_and(|line|
                self.list_gaps.rows.binary_search_by_key(line, |&(buffer, _)| buffer).is_ok())
        {
            px(self.list_gaps.step as f32)
        } else { px(0.) };
        let heading = self.visible_buffer_lines.get(ix).and_then(|line|
            self.list_gaps.heights.binary_search_by_key(line, |span| span.line).ok()
        ).map_or(px(0.), |i| px(self.list_gaps.heights[i].gap as f32));
        (self.line_height * above + gap + heading, self.line_height * below)
    }

    /// The top and height of each laid-out row, in `visible_buffer_lines` order.
    ///
    /// Tops are relative to the content origin and, as painted, rows after the
    /// ghost lines are shifted down by their height. A row's spacers are not
    /// part of its height; ghost lines stand between its text and the spacers
    /// below it.
    pub(super) fn row_extents(&self) -> impl Iterator<Item = (Pixels, Pixels)> + '_ {
        let mut top = self.visible_top;
        self.lines
            .iter()
            .zip(&self.visible_buffer_lines)
            .enumerate()
            .map(move |(ix, (line, &row))| {
                let (above, below) = self.spacers(ix);
                top += above;
                let height = line.size(self.line_height).height;
                let extent = (top, height);
                top += height;
                if let Some((ghost_row, ghost_height)) = self.ghost_lines
                    && ghost_row == row
                {
                    top += ghost_height;
                }
                top += below;
                extent
            })
    }

    /// The buffer row at `y`, relative to the content origin, and whether `y`
    /// is on one of its spacer rows. `None` above the first row, below the
    /// last and on ghost lines.
    pub(super) fn row_at(&self, y: Pixels) -> Option<(usize, bool)> {
        self.row_extents()
            .zip(&self.visible_buffer_lines)
            .enumerate()
            .find_map(|(ix, ((top, height), &row))| {
                let (above, below) = self.spacers(ix);
                let bottom = top + height;
                let below_top = match self.ghost_lines {
                    Some((ghost_row, ghost_height)) if ghost_row == row => bottom + ghost_height,
                    _ => bottom,
                };
                let spacer =
                    (y >= top - above && y < top) || (y >= below_top && y < below_top + below);
                (spacer || (y >= top && y < bottom)).then_some((row, spacer))
            })
    }

    #[cfg(test)]
    pub(super) fn local_row_y(&self, row_offset: isize) -> Pixels {
        self.visible_top + self.line_height * (row_offset as f32)
    }

    pub(super) fn set_lines(&mut self, mut lines: Vec<LineLayout>) {
        if !self.list_gaps.heights.is_empty() {
            for (line, &row) in lines.iter_mut().zip(&self.visible_buffer_lines) {
                line.row_height = Some(self.list_gaps.line_height(row, self.line_height));
            }
        }
        self.lines = Rc::new(lines);
    }

    pub(super) fn display_row_y(&self, display_row: usize) -> Pixels {
        let delta = display_row as f64 - self.anchor_display_row as f64;
        let extra = self.list_gaps.offset(display_row)
            - self.list_gaps.before(self.anchor_display_row);
        self.visible_top + px((f64::from(f32::from(self.line_height)) * delta + extra) as f32)
    }
}

#[cfg(test)]
mod heading_gap_tests {
    use super::*;

    #[test]
    fn compact_paragraph_rows_preserve_hit_testing() {
        let gaps = ListGaps {
            base: px(20.),
            heights: vec![
                HeightSpan { line: 1, line_end: 3, rows: 1..3, height: 4., prior: 0., gap: 0. },
                HeightSpan { line: 4, line_end: 5, rows: 4..5, height: 26., prior: -32., gap: 8. },
            ].into(),
            ..Default::default()
        };
        for (row, start) in [0., 20., 24., 28., 56., 82.].into_iter().enumerate() {
            assert_eq!(gaps.y(row, 20.), start);
            assert_eq!(gaps.row_at(start, 20.), row);
        }
        assert_eq!(gaps.row_at(27.99, 20.), 2);
        assert_eq!(gaps.line_height(2, px(20.)), px(4.));
        assert_eq!(gaps.line_height(3, px(20.)), px(20.));
    }

    #[test]
    fn wrapped_heading_has_one_gap_and_keeps_list_offsets() {
        let gaps = ListGaps {
            base: px(20.),
            rows: vec![(1, 1)].into(),
            step: 3.,
            heights: vec![
                HeightSpan { line: 1, line_end: 2, rows: 1..4, height: 24., prior: 0., gap: 8. },
                HeightSpan { line: 2, line_end: 3, rows: 4..5, height: 16., prior: 20., gap: 0. },
            ].into(),
            ..Default::default()
        };
        assert_eq!(gaps.before(1), 0.);
        for (row, start) in [0., 31., 55., 79., 103., 119.].into_iter().enumerate() {
            assert_eq!(gaps.y(row, 20.), start);
            assert_eq!(gaps.row_at(start, 20.), row);
        }
        assert_eq!(gaps.row_at(22., 20.), 1);
        assert_eq!(gaps.row_at(54.9, 20.), 1);
    }
}
