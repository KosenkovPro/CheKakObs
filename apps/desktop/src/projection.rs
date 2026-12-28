use super::*;
use std::ops::Range;
pub(super) type Parts = Vec<(Range<usize>, Option<char>)>;

/// Reserve an em for the vector control, independent of symbol font fallback.
pub(super) fn measure_as(ch: char) -> char {
    if matches!(ch, '☐' | '☑') { '\u{2003}' } else { ch }
}

/// Project a shaped fragment in one pass. Keep UTF-8 indices in the original
/// document so layout, pointer placement and selections use the same positions.
pub(super) fn project(
    parts: &[(Range<usize>, Option<char>)],
    images: &[live_media::InlineImage],
    properties_label: Option<&str>,
    start: usize,
    line: &mut ShapedLine,
    w: &mut Window,
) {
    let end = start + line.len();
    let first = parts.partition_point(|(r, _)| r.end <= start);
    let last = parts.partition_point(|(r, _)| r.start < end);
    let head = images.partition_point(|i| i.range.end <= start);
    let tail = images.partition_point(|i| i.range.start < end);
    let images = &images[head..tail];
    for i in images {
        i.projected.set(false);
    }
    if (first >= last && images.is_empty()) || line.text.is_empty() {
        return;
    }
    let parts = &parts[first..last];
    let mut merged;
    let parts = if images.is_empty() {
        parts
    } else {
        merged = parts.to_vec();
        // Loaded images own the entire embed, including link delimiters.
        merged.retain(|(r, _)| {
            images
                .get(images.partition_point(|i| i.range.end <= r.start))
                .is_none_or(|i| i.range.start >= r.end)
        });
        merged.extend(images.iter().map(|i| (i.range.clone(), Some(' '))));
        merged.sort_by_key(|(r, _)| r.start);
        &merged
    };
    // Do not collapse a partial token at a wrap, or a visually reordered row.
    if parts[0].0.start < start || parts.last().unwrap().0.end > end {
        return;
    }
    let glyphs = || line.runs.iter().flat_map(|run| run.glyphs.iter());
    if !glyphs().map(|g| g.index).is_sorted() {
        return;
    }
    let mut out: Vec<ShapedRun> = Vec::new();
    let mut emit = |id, glyph: ShapedGlyph| {
        if let Some(run) = out.last_mut()
            && run.font_id == id
        {
            run.glyphs.push(glyph);
        } else {
            out.push(ShapedRun {
                font_id: id,
                glyphs: std::iter::once(glyph).collect(),
            });
        }
    };
    let mut shift = px(0.);
    let mut i = 0;
    let mut skipped = None;
    for run in &line.runs {
        for g in &run.glyphs {
            let at = start + g.index;
            while i < parts.len() && parts[i].0.end <= at {
                if let Some(x) = skipped.take() {
                    shift += g.position.x - x;
                }
                i += 1;
            }
            if let Some((r, replacement)) = parts.get(i)
                && r.contains(&at)
            {
                if skipped.is_none() {
                    skipped = Some(g.position.x);
                    if let Some(ch) = replacement {
                        let symbol = match properties_label {
                            Some(label) if *ch == '⚙' && *r == (1..3) => label.to_owned(),
                            _ if matches!(ch, '☐' | '☑')
                                && matches!(line.text.get(r.start-start..r.end-start), Some("[ ]" | "[x]" | "[X]"))
                                => "\u{2003}".to_owned(),
                            _ => ch.to_string(),
                        };
                        let shape = w.text_system().shape_line(
                            symbol.clone().into(),
                            line.font_size,
                            &[w.text_style().to_run(symbol.len())],
                            None,
                        );
                        let advance = if measure_as(*ch) == *ch {
                            shape.width
                        } else {
                            let sample = measure_as(*ch).to_string();
                            w.text_system()
                                .shape_line(
                                    sample.clone().into(),
                                    line.font_size,
                                    &[w.text_style().to_run(sample.len())],
                                    None,
                                )
                                .width
                        };
                        let inset = (advance - shape.width) / 2.;
                        for icons in &shape.runs {
                            for icon in &icons.glyphs {
                                let mut icon = icon.clone();
                                icon.index = g.index;
                                icon.position.x += g.position.x - shift + inset;
                                emit(icons.font_id, icon);
                            }
                        }
                        shift -= if let Ok(j) =
                            images.binary_search_by_key(&r.start, |i| i.range.start)
                        {
                            images[j].projected.set(true);
                            images[j].advance
                        } else {
                            advance
                        };
                    }
                }
                continue;
            }
            let mut glyph = g.clone();
            glyph.position.x -= shift;
            emit(run.font_id, glyph);
        }
    }
    if let Some(x) = skipped {
        shift += line.width - x;
    }
    if out.is_empty() {
        return;
    }
    **line = Arc::new(LineLayout {
        font_size: line.font_size,
        width: (line.width - shift).max(px(0.)),
        ascent: line.ascent,
        descent: line.descent,
        runs: out,
        len: line.len(),
    });
}
