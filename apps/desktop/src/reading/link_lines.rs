use super::*;
use vault::theme_colors::BorderStyle;

pub(super) struct Stroke {
    pub range: std::ops::Range<usize>,
    pub pattern: BorderStyle,
    pub color: Rgba,
    pub thickness: Pixels,
}

pub(super) fn overlay(layout: &TextLayout, strokes: Vec<Stroke>) -> Option<AnyElement> {
    if strokes.is_empty() {
        return None;
    }
    let layout = layout.clone();
    Some(
        canvas(
            |_, _, _| (),
            move |_, _, w, _| {
                let origin = layout.bounds().origin;
                let height = layout.line_height();
                let mut top = origin.y;
                let mut base = 0;
                for line in layout.line_layouts() {
                    let plain = &line.unwrapped_layout;
                    let mut start = 0;
                    let breaks = line
                        .wrap_boundaries
                        .iter()
                        .map(|b| plain.runs[b.run_ix].glyphs[b.glyph_ix].index);
                    for end in breaks.chain(std::iter::once(line.len())) {
                        let first = strokes.partition_point(|s| s.range.end <= base + start);
                        for s in strokes[first..]
                            .iter()
                            .take_while(|s| s.range.start < base + end)
                        {
                            let lo = s.range.start.saturating_sub(base).max(start);
                            let hi = (s.range.end - base).min(end);
                            if hi <= lo {
                                continue;
                            }
                            let x = plain.x_for_index(lo);
                            let width = plain.x_for_index(hi) - x;
                            let ink = s.thickness.min(height);
                            let pos =
                                point(origin.x + x - plain.x_for_index(start), top + height - ink);
                            crate::note_path::border::paint_line(
                                Bounds::new(pos, size(width, ink)),
                                s.pattern,
                                s.color,
                                w,
                            );
                        }
                        top += height;
                        start = end;
                    }
                    base += line.len() + 1;
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element(),
    )
}
