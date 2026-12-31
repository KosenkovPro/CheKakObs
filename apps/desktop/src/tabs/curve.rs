use super::*;

/// A decoration outside the tab's content box. It neither participates in
/// flex layout nor steals the adjacent tab's close button or drag hitbox.
pub(crate) fn shoulders(
    metrics: vault::theme_colors::TabMetrics,
    background: u32,
    outline: u32,
) -> impl IntoElement {
    let width = metrics.outline_width;
    let radius = metrics.curve;
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let r = radius.min((f32::from(bounds.size.height) - width).max(0.));
            if r <= 0. {
                return;
            }
            // The absolute box starts inside the side borders. Each arc
            // continues the outside edge down to the strip baseline.
            let bottom = bounds.bottom();
            for (edge, sign) in [(bounds.left(), -1.), (bounds.right(), 1.)] {
                let centre = point(edge + px(sign * (r + width)), bottom - px(r + width));
                let arc = |path: &mut PathBuilder, inset: f32| {
                    let distance = r + inset;
                    path.move_to(centre - point(px(sign * distance), px(0.)));
                    for i in 1..=12 {
                        let angle = std::f32::consts::FRAC_PI_2 * i as f32 / 12.;
                        let (sin, cos) = angle.sin_cos();
                        path.line_to(
                            centre + point(px(-sign * distance * cos), px(distance * sin)),
                        );
                    }
                };
                let mut fill = PathBuilder::fill();
                arc(&mut fill, 0.);
                fill.line_to(point(centre.x, bottom));
                fill.line_to(point(edge, bottom));
                fill.line_to(point(edge, centre.y));
                fill.close();
                if let Ok(path) = fill.build() {
                    w.paint_path(path, rgba(background));
                }
                if width > 0. {
                    let mut line = PathBuilder::stroke(px(width));
                    arc(&mut line, width * 0.5);
                    if let Ok(path) = line.build() {
                        w.paint_path(path, rgba(outline));
                    }
                }
            }
        },
    )
    .absolute()
    .left_0()
    .right_0()
    .bottom_0()
    .h(px(radius + width))
}
