use super::*;
use gpui_component::input::TextDecoration;

pub(crate) fn decorations(
    blocks: &[vault::EditorCode],
    window: &Range<usize>,
    light: bool,
    ready: bool,
) -> Vec<TextDecoration> {
    let mut result = Vec::new();
    let background = reading::colors::color(
        light,
        "--code-background",
        rgb(if light { 0xeeeef1 } else { 0x29292e }),
    );
    let foreground = reading::colors::get(light, "--code-normal");
    let first = blocks.partition_point(|b| b.range.end <= window.start);
    for block in blocks[first..]
        .iter()
        .take_while(|b| b.range.start < window.end)
    {
        let start = block.range.start.max(window.start);
        let end = block.range.end.min(window.end);
        if start >= end {
            continue;
        }
        let mut base = TextDecoration::new(
            start..end,
            HighlightStyle {
                color: foreground.map(Into::into),
                background_color: Some(background.into()),
                ..Default::default()
            },
        );
        base.font_family = Some(crate::fonts::mono().into());
        base.font_fallbacks = Some(crate::fonts::Family::Code.fallbacks());
        result.push(base);
        let Some(code) = block.code.as_ref().filter(|_| ready) else {
            continue;
        };
        let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = cache.get(&key(code)) else {
            continue;
        };
        let palette = &entry.themes[usize::from(light)];
        let i = block
            .segments
            .partition_point(|(range, _)| range.end <= start);
        for (range, offset) in block.segments[i..]
            .iter()
            .take_while(|(range, _)| range.start < end)
        {
            let from = offset + start.saturating_sub(range.start);
            let to = offset + range.end.min(end) - range.start;
            let first = palette
                .spans
                .partition_point(|&(_, stop, _)| stop as usize <= from);
            for &(a, b, style) in &palette.spans[first..] {
                if a as usize >= to {
                    break;
                }
                let left = range.start + (a as usize).max(from) - offset;
                let right = range.start + (b as usize).min(to) - offset;
                if left < right {
                    result.push(TextDecoration::new(
                        left..right,
                        palette.styles[style as usize].resolve(light),
                    ));
                }
            }
        }
    }
    result
}
