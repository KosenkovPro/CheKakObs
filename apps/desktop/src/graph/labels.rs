use super::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use unicode_segmentation::UnicodeSegmentation;

const LIMIT: usize = 160;

pub(super) struct Label {
    pub text: String,
    pub bounds: Bounds<Pixels>,
    pub opacity: f32,
}

// Apply the shaping budget after prioritizing the entire visible set.
// The worst retained candidate is always at the top of the heap.
#[derive(Default)]
pub(super) struct Candidates(BinaryHeap<(bool, bool, Reverse<usize>, usize)>);

impl Candidates {
    pub fn offer(&mut self, i: usize, focused: bool, pinned: bool, sources: usize) {
        let rank = (!focused, !pinned, Reverse(sources), i);
        if self.0.len() < LIMIT {
            self.0.push(rank);
        } else if let Some(mut worst) = self.0.peek_mut()
            && rank < *worst
        {
            *worst = rank;
        }
    }

    pub fn ordered(self) -> impl Iterator<Item = usize> {
        self.0.into_sorted_vec().into_iter().map(|rank| rank.3)
    }
}

pub(super) fn opacity(zoom: f32, scale: f32, threshold: f32) -> f32 {
    // Smooth both the user's zoom threshold and the density cutoff.
    let smooth = |t: f32| {
        let t = t.clamp(0., 1.);
        t * t * (3. - 2. * t)
    };
    let zoom_alpha = if threshold == 0. {
        1.
    } else {
        smooth((zoom / threshold - 0.8) / 0.4)
    };
    zoom_alpha * smooth((scale - 0.16) / 0.16)
}

pub(super) fn name(node: &vault::graph::Node, focused: bool) -> String {
    let path = if focused || node.kind == Kind::Tag {
        node.path.as_str()
    } else {
        node.path.rsplit('/').next().unwrap_or(&node.path)
    };
    let path = if node.kind == Kind::Note {
        path.strip_suffix(".md").unwrap_or(path)
    } else {
        path
    };
    path.replace(['\n', '\r'], " ")
}

// Shorten the parent path first, retaining the filename on narrow canvases.
pub(super) fn shorten(text: &str, width_fraction: f32) -> String {
    let glyphs: Vec<_> = text.graphemes(true).collect();
    let keep = ((glyphs.len() as f32 * width_fraction) as usize)
        .saturating_sub(2)
        .min(glyphs.len().saturating_sub(1));
    let head = if text.contains('/') { 0 } else { keep / 2 };
    format!(
        "{}…{}",
        glyphs[..head].concat(),
        glyphs[glyphs.len() - (keep - head)..].concat()
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "Keep layout inputs separate from the state of the rendered view"
)]
pub(super) fn place(
    canvas: Bounds<Pixels>,
    overlay: Option<Bounds<Pixels>>,
    point_on_graph: Point<Pixels>,
    radius: Pixels,
    width: Pixels,
    height: Pixels,
    placed: &[Bounds<Pixels>],
    dots: Option<&dots::Painted>,
) -> Option<Bounds<Pixels>> {
    if width > canvas.size.width || height > canvas.size.height {
        return None;
    }
    let p = point_on_graph;
    let gap = px(3.);
    let x = (p.x - width * 0.5).clamp(canvas.left(), (canvas.right() - width).max(canvas.left()));
    let y = (p.y - height * 0.5).clamp(canvas.top(), (canvas.bottom() - height).max(canvas.top()));
    let clear = |a: Bounds<Pixels>, b: Bounds<Pixels>| {
        a.right() + gap <= b.left()
            || a.left() >= b.right() + gap
            || a.bottom() + px(1.) <= b.top()
            || a.top() >= b.bottom() + px(1.)
    };
    [
        point(x, p.y + radius + gap),
        point(x, p.y - radius - gap - height),
        point(p.x + radius + gap, y),
        point(p.x - radius - gap - width, y),
    ]
    .into_iter()
    .map(|origin| Bounds::new(origin, size(width, height)))
    .find(|&rect| {
        rect.left() >= canvas.left()
            && rect.right() <= canvas.right()
            && rect.top() >= canvas.top()
            && rect.bottom() <= canvas.bottom()
            && overlay.is_none_or(|other| clear(rect, other))
            && placed.iter().all(|&other| clear(rect, other))
            && dots.is_none_or(|dots| !dots.intersects_label(rect))
    })
}
