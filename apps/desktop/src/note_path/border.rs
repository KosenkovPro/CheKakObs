use super::*;
use vault::theme_colors::{BorderStyle as Line, TaskStyle};

pub(crate) fn header_border(bar: Div, style: TaskStyle, text: Rgba) -> Div {
    let Some((width, color)) = style.file_header_border() else {
        return bar;
    };
    let Some(line) = style.file_border_style() else {
        return bar;
    };
    let ink = color.map(rgba).unwrap_or(text);
    if line == Line::Solid {
        return bar.border_b(px(width)).border_color(ink);
    }
    bar.relative().pb(px(width)).child(
        canvas(
            |_, _, _| (),
            move |bounds, _, w, _| paint_line(bounds, line, ink, w),
        )
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(width)),
    )
}

pub(crate) fn paint_line(bounds: Bounds<Pixels>, line: Line, ink: Rgba, w: &mut Window) {
    let length = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if length <= 0. || height <= 0. || ink.a == 0. {
        return;
    }
    let scale = w.scale_factor().max(0.1);
    let mut strip = |top: f32, thickness: f32, color: Rgba| {
        let area = Bounds::new(
            bounds.origin + point(px(0.), px(top)),
            size(bounds.size.width, px(thickness)),
        );
        w.paint_quad(fill(area, color));
    };
    match line {
        Line::Dotted | Line::Dashed | Line::Double => {
            if let Some(pattern) = underline_pattern(line) {
                pattern.paint(bounds, ink.into(), w);
            }
        }
        Line::Solid => strip(0., height, ink),
        Line::Inset | Line::Outset | Line::Ridge | Line::Groove => {
            let light = Rgba {
                r: ink.r * 0.7 + 0.3,
                g: ink.g * 0.7 + 0.3,
                b: ink.b * 0.7 + 0.3,
                ..ink
            };
            let dark = Rgba {
                r: ink.r * 0.7,
                g: ink.g * 0.7,
                b: ink.b * 0.7,
                ..ink
            };
            let (inner, outer) = if matches!(line, Line::Inset | Line::Groove) {
                (dark, light)
            } else {
                (light, dark)
            };
            if matches!(line, Line::Ridge | Line::Groove) && height * scale >= 2. {
                let half = (height * scale / 2.).floor() / scale;
                strip(0., half, inner);
                strip(half, height - half, outer);
            } else {
                strip(0., height, outer);
            }
        }
    }
}

pub(crate) fn underline_pattern(line: Line) -> Option<gpui_component::input::UnderlinePattern> {
    use gpui_component::input::UnderlinePattern;
    match line {
        Line::Dotted => Some(UnderlinePattern::Dotted),
        Line::Dashed => Some(UnderlinePattern::Dashed),
        Line::Double => Some(UnderlinePattern::Double),
        _ => None,
    }
}
