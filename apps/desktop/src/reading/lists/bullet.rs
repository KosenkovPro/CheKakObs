use super::*;

#[derive(Clone, Copy)]
pub(crate) struct Bullet {
    pub side: Pixels,
    pub pad: Pixels,
    radius: Pixels,
    border: Pixels,
    edge: Option<u32>,
    matrix: Option<[f32; 6]>,
}

pub(crate) fn bullet(style: vault::theme_colors::TaskStyle, em: f32) -> Option<Bullet> {
    let side = style
        .bullet_size
        .map_or(em * 0.32, |v| v.pixels(em, 16., 0.))
        .clamp(0., em);
    let border = style
        .bullet_border(em, side)
        .filter(|(width, _)| *width > 0.);
    let matrix = style
        .bullet_matrix(em, side)
        .filter(|m| *m != [1., 0., 0., 1., 0., 0.]);
    if style.bullet_size.is_none()
        && style.bullet_radius.is_none()
        && style.bullet_pad.is_none()
        && border.is_none()
        && matrix.is_none()
    {
        return None;
    }
    let radius = style
        .bullet_radius
        .map_or(side / 2., |v| v.pixels(em, 16., side))
        .clamp(0., side / 2.);
    let pad = style
        .bullet_pad
        .map_or(em * 0.5, |v| v.pixels(em, 16., side))
        .clamp(0., 48.);
    let (width, color) = border.unwrap_or_default();
    Some(Bullet {
        side: px(side),
        radius: px(radius),
        pad: px(pad),
        border: px(width),
        edge: color,
        matrix,
    })
}

impl Bullet {
    // A rounded square is the sum of an inset square and a disc. Their
    // projections give the exact bounding rectangle even under skew.
    pub(crate) fn ink_bounds(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let Some([a, b, c, d, tx, ty]) = self.matrix else {
            return bounds;
        };
        let center = bounds.center() + point(px(tx), px(ty));
        if (a * d - b * c).abs() < 0.000001 {
            return Bounds::new(center, size(px(0.), px(0.)));
        }
        let extent = |x: f32, y: f32| {
            (self.side * 0.5 - self.radius) * (x.abs() + y.abs()) + self.radius * x.hypot(y)
        };
        let x = extent(a, c);
        let y = extent(b, d);
        Bounds::new(center - point(x, y), size(x * 2., y * 2.))
    }

    pub(crate) fn describe(&self) -> serde_json::Value {
        let ink = self.ink_bounds(Bounds::new(
            point(px(0.), px(0.)),
            size(self.side, self.side),
        ));
        serde_json::json!({
            "sidePx": f32::from(self.side), "radiusPx": f32::from(self.radius),
            "paddingEndPx": f32::from(self.pad), "borderPx": f32::from(self.border),
            "borderColor":self.edge.map_or_else(||"currentColor".to_owned(),|v|format!("#{v:08x}")),
            "matrix":self.matrix.unwrap_or([1.,0.,0.,1.,0.,0.]),
            "inkBoundsPx":[f32::from(ink.left()),f32::from(ink.top()),f32::from(ink.size.width),f32::from(ink.size.height)]
        })
    }

    // All surfaces reserve the untransformed advance. Only ink is transformed.
    pub(crate) fn paint(&self, bounds: Bounds<Pixels>, color: Rgba, w: &mut Window) {
        if self.side <= px(0.) {
            return;
        }
        let edge = self.edge.map(rgba).unwrap_or(color);
        let Some([a, b, c, d, tx, ty]) = self.matrix else {
            w.paint_quad(fill(bounds, color).corner_radii(self.radius));
            if self.border > px(0.) {
                w.paint_quad(
                    outline(bounds, edge, BorderStyle::Solid)
                        .corner_radii(self.radius)
                        .border_widths(self.border),
                );
            }
            return;
        };
        if (a * d - b * c).abs() < 0.000001 {
            return;
        }
        let center = bounds.center() + point(px(tx), px(ty));
        let half = f32::from(self.side) / 2.;
        let radius = f32::from(self.radius);
        // Trace the inner contour in reverse. This keeps translucent borders
        // inside the marker box under nonuniform scales and reflections.
        let contour = |path: &mut PathBuilder, inset: f32, reverse: bool| {
            let outer = half - inset;
            if outer <= 0. {
                return;
            }
            let r = (radius - inset).max(0.);
            let corner = outer - r;
            let steps = if r == 0. { 1 } else { 6 };
            let count = 4 * (steps + 1);
            for k in 0..count {
                let index = if reverse { count - 1 - k } else { k };
                let quadrant = index / (steps + 1);
                let local = index % (steps + 1);
                if r == 0. && local != 0 {
                    continue;
                }
                let angle =
                    (quadrant as f32 + local as f32 / steps as f32) * std::f32::consts::FRAC_PI_2;
                let (sin, cos) = angle.sin_cos();
                let x = if quadrant == 0 || quadrant == 3 {
                    corner
                } else {
                    -corner
                } + r * cos;
                let y = if quadrant < 2 { corner } else { -corner } + r * sin;
                let pos = center + point(px(a * x + c * y), px(b * x + d * y));
                if k == 0 || (reverse && k == 1 && r == 0.) {
                    path.move_to(pos);
                } else {
                    path.line_to(pos);
                }
            }
            path.close();
        };
        let mut shape = PathBuilder::fill();
        contour(&mut shape, 0., false);
        if let Ok(path) = shape.build() {
            w.paint_path(path, color);
        }
        if self.border > px(0.) {
            let mut ring = PathBuilder::fill();
            contour(&mut ring, 0., false);
            contour(&mut ring, f32::from(self.border), true);
            if let Ok(path) = ring.build() {
                w.paint_path(path, edge);
            }
        }
    }

    pub(crate) fn render(self, em: f32, normal: Rgba, hover: Rgba) -> Div {
        self.render_scaled(em, normal, hover, 1.)
    }

    pub(crate) fn render_scaled(mut self, em: f32, normal: Rgba, hover: Rgba, scale: f32) -> Div {
        let scaled = |v: Pixels| px(f32::from(v) * scale);
        self.side = scaled(self.side);
        self.pad = scaled(self.pad);
        self.radius = scaled(self.radius);
        self.border = scaled(self.border);
        if let Some(matrix) = self.matrix.as_mut() {
            matrix[4] *= scale;
            matrix[5] *= scale;
        }
        let side = self.side;
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_end()
            .h(px(em * 1.5))
            .min_w(px(STEP * scale).max(side + self.pad))
            .pr(self.pad)
            .child(
                canvas(
                    move |bounds, w, _| {
                        w.insert_hitbox(self.ink_bounds(bounds), HitboxBehavior::Normal)
                    },
                    move |bounds, hit, w, _| {
                        let hovered = hit.is_hovered(w);
                        self.paint(bounds, if hovered { hover } else { normal }, w);
                        if hover != normal {
                            w.on_mouse_event(move |_: &MouseMoveEvent, phase, w, _| {
                                if phase.capture() && hovered != hit.is_hovered(w) {
                                    w.refresh();
                                }
                            });
                            if hovered {
                                w.on_mouse_event(|_: &gpui::MouseExitEvent, phase, w, _| {
                                    if phase.capture() {
                                        w.refresh();
                                    }
                                });
                            }
                        }
                    },
                )
                .flex_none()
                .size(side),
            )
    }
}
