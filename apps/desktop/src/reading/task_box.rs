use super::*;

/// Keep the text prefix in the reading model for selection, search and export.
/// The visible check mark uses geometry independent of installed symbol fonts.
pub(crate) fn control(
    id: (&'static str, usize),
    text: &str,
    done: bool,
    light: bool,
    font: u8,
    lang: vault::UiLanguage,
) -> Stateful<Div> {
    let caption = text.trim_start_matches(['☑', '☐']).trim();
    let name = if caption.is_empty() {
        lang.text("Задача", "Task").to_owned()
    } else {
        caption.chars().take(180).collect()
    };
    let (width, height) = slot(colors::tasks(light), font as f32);
    div()
        .id(id)
        .role(Role::CheckBox)
        .aria_label(name)
        .aria_toggled(if done { Toggled::True } else { Toggled::False })
        .flex_none()
        .w(width)
        .h(height)
        .cursor_pointer()
        .child(icon(done, light, font as f32, None))
}

// Limit the effect of imported lengths on surrounding layout. The inline
// editor has a fixed line box, while the reader can reserve a larger slot.
pub(crate) fn slot(style: vault::theme_colors::TaskStyle, em: f32) -> (Pixels, Pixels) {
    let line = em * 1.4;
    let size = style
        .size
        .map_or(line * 0.69, |v| v.pixels(em, 16., 0.))
        .clamp(3., line * 2.);
    let margin = style
        .margin
        .map_or(0., |v| v.pixels(em, 16., size))
        .clamp(0., em);
    (
        px((size + margin + 4.).max(23.).max(line * 0.9)),
        px(line.max(size)),
    )
}

pub(crate) fn icon(
    done: bool,
    light: bool,
    em: f32,
    preview: Option<Arc<vault::theme_colors::Colors>>,
) -> impl IntoElement {
    canvas(
        |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hit, w, _| {
            let hovered = hit.is_hovered(w);
            if let Some(preview) = &preview {
                paint_with(
                    bounds,
                    light,
                    done,
                    hovered,
                    w,
                    em,
                    preview.tasks(light),
                    |name, fallback| preview.get(light, name).map(rgba).unwrap_or(fallback),
                );
            } else {
                paint(bounds, light, done, hovered, em, w);
            }
            w.on_mouse_event(move |_: &MouseMoveEvent, phase, w, _| {
                if phase.capture() && hovered != hit.is_hovered(w) {
                    w.refresh();
                }
            });
        },
    )
    .size_full()
}

pub(crate) fn paint(
    area: Bounds<Pixels>,
    light: bool,
    done: bool,
    hovered: bool,
    em: f32,
    w: &mut Window,
) {
    paint_with(
        area,
        light,
        done,
        hovered,
        w,
        em,
        colors::tasks(light),
        |name, fallback| colors::color(light, name, fallback),
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_with(
    area: Bounds<Pixels>,
    light: bool,
    done: bool,
    hovered: bool,
    w: &mut Window,
    em: f32,
    style: vault::theme_colors::TaskStyle,
    color: impl Fn(&str, Rgba) -> Rgba,
) {
    let rem = f32::from(w.rem_size());
    let desired = style
        .size
        .map_or(area.size.height * 0.69, |v| px(v.pixels(em, rem, 0.)));
    let side = desired
        .max(px(3.))
        .min(area.size.width)
        .min(area.size.height)
        .round();
    if side < px(3.) {
        return;
    }
    let margin = style
        .margin
        .map_or(px(0.), |v| px(v.pixels(em, rem, f32::from(side))))
        .max(-side * 0.25)
        .min((area.size.width - side).max(px(0.)));
    let origin = point(
        (area.left() + margin).round(),
        (area.center().y - side * 0.5).round(),
    );
    let rect = Bounds::new(origin, size(side, side));
    let radius = style
        .radius
        .map_or(side * 0.21, |v| px(v.pixels(em, rem, f32::from(side))))
        .max(px(0.))
        .min(side * 0.5);
    let accent = color(
        "--interactive-accent",
        rgb(if light { 0x7852ce } else { 0x9571dc }),
    );
    if !done {
        let normal = color(
            "--checkbox-border-color",
            color("--text-faint", rgb(if light { 0x99969f } else { 0x88858c })),
        );
        let border = if hovered {
            color("--checkbox-border-color-hover", accent)
        } else {
            normal
        };
        w.paint_quad(
            outline(rect, border, BorderStyle::Solid)
                .corner_radii(radius)
                .border_widths((side * 0.09).max(px(1.))),
        );
        return;
    }
    let normal = color("--checkbox-color", accent);
    let background = if hovered {
        color(
            "--checkbox-color-hover",
            Rgba {
                r: normal.r * 0.88,
                g: normal.g * 0.88,
                b: normal.b * 0.88,
                ..normal
            },
        )
    } else {
        normal
    };
    w.paint_quad(fill(rect, background).corner_radii(radius));
    let mut tick = PathBuilder::stroke((side * 0.13).max(px(1.)));
    let pos = |x: f32, y: f32| origin + point(side * x, side * y);
    tick.move_to(pos(0.20, 0.50));
    tick.line_to(pos(0.42, 0.72));
    tick.line_to(pos(0.81, 0.28));
    if let Ok(path) = tick.build() {
        w.paint_path(path, color("--checkbox-marker-color", rgb(0xffffff)));
    }
}
