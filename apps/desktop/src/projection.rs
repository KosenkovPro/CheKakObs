use super::*;
use std::ops::Range;
pub(super) type Parts = Vec<(Range<usize>, Option<char>)>;

/// Physical indentation belongs to the outermost marker on a source line.
/// A continuation keeps any extra whitespace beyond its item's leading prefix.
pub(super) fn list_indents(
    source: &str,
    items: &[vault::LiveListItem],
) -> Arc<[(Range<usize>, usize)]> {
    if !items.iter().any(|item| item.depth > 1) {
        return Arc::from([]);
    }
    let mut runs = Vec::new();
    let mut pending = items.iter().peekable();
    let mut stack = Vec::new();
    let mut start = 0;
    for line in source.split_inclusive('\n') {
        let end = start + line.len();
        while stack.last().is_some_and(|&(until, _, _, _)| until <= start) {
            stack.pop();
        }
        // A quote owns the bar and one optional separator. Only the
        // following list whitespace should expand, including inside callouts.
        let mut base = 0;
        let mut quotes = 0;
        let prefix = loop {
            let white = line[base..]
                .bytes()
                .take_while(|b| matches!(b, b' ' | b'\t'))
                .count();
            if line.as_bytes().get(base + white) != Some(&b'>') {
                break white;
            }
            quotes += 1;
            base += white + 1;
            if matches!(line.as_bytes().get(base), Some(b' ' | b'\t')) {
                base += 1;
            }
        };
        let mut marker = false;
        while let Some(item) = pending.next_if(|item| item.marker.start < end) {
            if marker {
                continue;
            }
            marker = true;
            let levels = item.depth.saturating_sub(1).min(16);
            let bytes = if item.marker.start == start + base + prefix {
                prefix
            } else {
                0
            };
            stack.push((item.end, bytes, levels, quotes));
        }
        if let Some(&(_, bytes, levels, depth)) = stack.last()
            && quotes == depth
            && levels > 0
            && bytes > 0
            && prefix >= bytes
        {
            runs.push((start + base..start + base + bytes, levels));
        }
        start = end;
    }
    runs.into()
}

pub(super) struct ListLabel {
    pub row: usize,
    pub range: Range<usize>,
    pub text: SharedString,
    pub dot: Option<reading::lists::Bullet>,
    pub projected: std::cell::Cell<bool>,
    pub light: bool,
    pub folded: bool,
}

impl ListLabel {
    pub fn width(&self) -> Option<Pixels> {
        if self.text.is_empty() {
            Some(px(0.))
        } else {
            self.dot.as_ref().map(|b| b.side + b.pad)
        }
    }
}

/// Reserve an em for the vector control, independent of symbol font fallback.
pub(super) fn measure_as(ch: char) -> char {
    if matches!(ch, '☐' | '☑') {
        '\u{2003}'
    } else {
        ch
    }
}

/// Project a shaped fragment in one pass. Keep UTF-8 indices in the original
/// document so layout, pointer placement and selections use the same positions.
/// A standalone preview owns the embed. Collapse a verified trailing block
/// marker with it without extending the editable source range of the embed.
pub(super) fn project_block(
    header: &Range<usize>,
    parts: &Parts,
    line: &mut ShapedLine,
    w: &mut Window,
) {
    let start = header.start;
    let mut end = header.end;
    let next = parts.partition_point(|(r, _)| r.start < end);
    if let Some((id, None)) = parts.get(next)
        && id.end <= start + line.len()
        && line
            .text
            .get(end - start..id.start - start)
            .is_some_and(|s| s.trim().is_empty())
        && line
            .text
            .get(id.start - start..id.end - start)
            .is_some_and(|s| s.starts_with('^'))
    {
        end = id.end;
    }
    project(&[(start..end, Some(' '))], &[], None, start, line, w);
}

pub(super) fn project(
    parts: &[(Range<usize>, Option<char>)],
    images: &[live_media::InlineImage],
    properties_label: Option<&str>,
    start: usize,
    line: &mut ShapedLine,
    w: &mut Window,
) {
    project_lists(parts, images, &[], properties_label, start, line, w)
}

pub(super) fn project_lists(
    parts: &[(Range<usize>, Option<char>)],
    images: &[live_media::InlineImage],
    markers: &[ListLabel],
    properties_label: Option<&str>,
    start: usize,
    line: &mut ShapedLine,
    w: &mut Window,
) {
    let end = start + line.len();
    let markers = &markers[markers.partition_point(|m| m.range.end <= start)
        ..markers.partition_point(|m| m.range.start < end)];
    for marker in markers {
        marker.projected.set(false);
    }
    let first = parts.partition_point(|(r, _)| r.end <= start);
    let last = parts.partition_point(|(r, _)| r.start < end);
    let head = images.partition_point(|i| i.range.end <= start);
    let tail = images.partition_point(|i| i.range.start < end);
    let images = &images[head..tail];
    for i in images {
        i.projected.set(false);
    }
    if (first >= last && images.is_empty() && markers.is_empty()) || line.text.is_empty() {
        return;
    }
    let parts = &parts[first..last];
    let mut merged;
    let parts = if images.is_empty() && markers.is_empty() {
        parts
    } else {
        merged = parts.to_vec();
        // Loaded images own the entire embed, including link delimiters.
        merged.retain(|(r, _)| {
            images
                .get(images.partition_point(|i| i.range.end <= r.start))
                .is_none_or(|i| i.range.start >= r.end)
        });
        merged.retain(|(range, _)| {
            markers
                .binary_search_by_key(&range.start, |m| m.range.start)
                .is_err()
        });
        merged.extend(markers.iter().map(|m| (m.range.clone(), Some(' '))));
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
                        let marker = markers
                            .binary_search_by_key(&r.start, |m| m.range.start)
                            .ok()
                            .map(|index| &markers[index]);
                        let symbol = match properties_label {
                            // Shape a blank even for a hidden label to retain a caret boundary.
                            _ if let Some(m) = marker => {
                                if m.text.is_empty() {
                                    " ".to_owned()
                                } else {
                                    m.text.to_string()
                                }
                            }
                            Some(label) if *ch == '⚙' && *r == (1..3) => label.to_owned(),
                            _ if matches!(ch, '☐' | '☑')
                                && matches!(
                                    line.text.get(r.start - start..r.end - start),
                                    Some("[ ]" | "[x]" | "[X]")
                                ) =>
                            {
                                "\u{2003}".to_owned()
                            }
                            _ => ch.to_string(),
                        };
                        let shape = w.text_system().shape_line(
                            symbol.clone().into(),
                            line.font_size,
                            &[w.text_style().to_run(symbol.len())],
                            None,
                        );
                        let advance = if let Some(m) = marker {
                            m.projected.set(true);
                            m.width().unwrap_or(shape.width)
                        } else if measure_as(*ch) == *ch {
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
                        let inset = if marker.is_some() {
                            px(0.)
                        } else {
                            (advance - shape.width) / 2.
                        };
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
