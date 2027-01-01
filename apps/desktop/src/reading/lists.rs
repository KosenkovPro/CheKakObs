use super::*;
use vault::ListMarker;

pub(crate) fn hidden_rows(rows: &[vault::ReadingLine]) -> Vec<bool> {
    let mut hidden = vec![false; rows.len()];
    let mut until = 0;
    for (i, row) in rows.iter().enumerate() {
        hidden[i] = i < until
            || row.parent_callout.is_some_and(|p| {
                hidden[p] || rows[p].callout.as_ref().and_then(|c| c.fold) == Some(true)
            });
        if !hidden[i]
            && row.layout.folded
            && let Some(end) = row.layout.fold_end
        {
            until = end;
        }
    }
    hidden
}

const STEP: f32 = 23.;

pub(crate) fn plain_indent(layout: vault::ReadingLayout, font: u8) -> f32 {
    layout.indent_columns.unwrap_or(0).min(48) as f32 * f32::from(font) * 0.45
}

pub(crate) fn step(style: vault::theme_colors::TaskStyle, em: f32, default: f32) -> f32 {
    style
        .indent
        .map_or(default, |v| v.pixels(em, 16., 0.).clamp(0., 64.))
}

pub(crate) fn spacing(style: vault::theme_colors::TaskStyle, em: f32) -> f32 {
    style
        .spacing
        .map_or(0., |v| v.pixels(em, 16., 0.).clamp(0., 48.))
}

pub(crate) fn paragraph_gap(style: vault::theme_colors::TaskStyle, em: f32) -> Option<f32> {
    style
        .paragraph_spacing
        .map(|v| v.pixels(em, 16., 0.).clamp(0., 128.))
}

pub(crate) fn paragraph_row(
    layout: vault::ReadingLayout,
    style: vault::theme_colors::TaskStyle,
    em: f32,
) -> Option<Pixels> {
    if layout.paragraph_gap_rows == 0 {
        return None;
    }
    Some(px(
        paragraph_gap(style, em)? / layout.paragraph_gap_rows as f32
    ))
}

pub(crate) fn heading_gap(style: vault::theme_colors::TaskStyle, em: f32) -> Option<f32> {
    style
        .heading_spacing
        .map(|v| v.pixels(em, 16., 0.).clamp(0., 128.))
}

pub(crate) fn heading_margin(
    line: &vault::ReadingLine,
    style: vault::theme_colors::TaskStyle,
    em: f32,
) -> Pixels {
    if line
        .layout
        .heading_rows
        .is_some_and(|(first, _)| line.source_row != first)
    {
        return px(0.);
    }
    px(heading_gap(style, em).unwrap_or_default())
}

pub(crate) fn gap(layout: vault::ReadingLayout, font: u8, light: bool) -> Pixels {
    px(if layout.marker.is_some() {
        spacing(colors::tasks(light), font as f32)
    } else {
        0.
    })
}

pub(crate) fn indent(depth: usize, font: u8, light: bool) -> f32 {
    depth.saturating_sub(1).min(16) as f32 * step(colors::tasks(light), font as f32, STEP)
}

// A single decoration spans the entire row, including wrapped content. It does
// not take part in flex layout, text selection or the row's pointer handling.
pub(crate) fn guides(layout: vault::ReadingLayout, font: u8, light: bool) -> impl IntoElement {
    let style = colors::tasks(light);
    let stride = step(style, font as f32, STEP);
    let gutter = style.folding_offset(f32::from(font)).unwrap_or(17.);
    let count = if stride > 0. {
        layout.list_depth.saturating_sub(1).min(16)
    } else {
        0
    };
    let color = colors::color(
        light,
        "--indentation-guide-color",
        rgba(if light { 0x00000022 } else { 0xffffff24 }),
    );
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let mut columns = layout.plain_guides;
            while columns != 0 {
                let at = columns.trailing_zeros();
                columns &= columns - 1;
                let left = bounds.left() + px(gutter - 2. + at as f32 * f32::from(font) * 0.45);
                w.paint_quad(fill(
                    Bounds::new(point(left, bounds.top()), size(px(1.), bounds.size.height)),
                    color,
                ));
            }
            for level in 0..count {
                let left = bounds.left() + px(gutter + 15. + stride * level as f32);
                w.paint_quad(fill(
                    Bounds::new(point(left, bounds.top()), size(px(1.), bounds.size.height)),
                    color,
                ));
            }
        },
    )
    .absolute()
    .left(px(
        -indent(layout.list_depth, font, light) - plain_indent(layout, font)
    ))
    .right_0()
    .top_0()
    .bottom_0()
}

mod bullet;
pub(crate) use bullet::{Bullet, bullet};

pub(crate) fn marker(style: vault::ReadingLayout, light: bool, font: u8) -> Div {
    scaled_marker(style, light, font, 1.)
}

pub(crate) fn scaled_marker(style: vault::ReadingLayout, light: bool, font: u8, scale: f32) -> Div {
    let normal = colors::list_marker(light, style.folded);
    let hover = colors::color(light, "--list-marker-color-hover", normal);
    if matches!(style.marker, Some(ListMarker::Bullet))
        && let Some(dot) = bullet(colors::tasks(light), font as f32)
    {
        return dot.render_scaled(font as f32 * scale, normal, hover, scale);
    }
    div()
        .min_w(px(STEP * scale))
        .flex_none()
        .pr(px(8. * scale))
        .text_right()
        .text_color(normal)
        .hover(move |el| el.text_color(hover))
        .child(marker_label(style, light))
}

pub(crate) fn marker_label(style: vault::ReadingLayout, light: bool) -> String {
    match style.marker {
        Some(ListMarker::Number(n)) => colors::tasks(light)
            .numbering
            .map_or_else(|| format!("{n}."), |v| v.label(n)),
        Some(ListMarker::Bullet) => vault::list_bullet(style.list_depth).to_string(),
        None => String::new(),
    }
}

pub(crate) fn heading_text<T: Styled>(
    view: T,
    style: vault::theme_colors::TaskStyle,
    level: usize,
    em: f32,
    fallback: f32,
) -> T {
    heading_text_with_font(
        view,
        style,
        level,
        em,
        fallback,
        crate::fonts::heading(level),
    )
}

pub(crate) fn heading_text_with_font<T: Styled>(
    mut view: T,
    style: vault::theme_colors::TaskStyle,
    level: usize,
    em: f32,
    fallback: f32,
    font: Option<crate::fonts::HeadingFont>,
) -> T {
    if let Some((name, fallbacks)) = font {
        view.text_style().font_fallbacks = Some(fallbacks);
        view = view.font_family(name);
    }
    let size = style.heading_size(level, em).unwrap_or(fallback);
    let weight = style
        .heading_weight(level)
        .map(FontWeight)
        .unwrap_or_else(|| FontWeight(style.semibold_weight()));
    let mut view = view.text_size(px(size)).font_weight(weight);
    if let Some(height) = style.heading_line_height(level, size) {
        view = view.line_height(relative(height));
    }
    if style.heading_italic(level) == Some(true) {
        view.italic()
    } else {
        view
    }
}

pub(crate) fn editor_scale(style: vault::theme_colors::TaskStyle, level: usize, em: f32) -> u8 {
    // Keep the existing editor font scale independent of the line interval.
    if let Some(size) = style.heading_size(level, em) {
        (100. * size / em).round().clamp(100., 150.) as u8
    } else {
        (100. + (heading_scale(level) - 1.) * 48.).round() as u8
    }
}

pub(crate) fn editor_heading_height(
    style: vault::theme_colors::TaskStyle,
    level: usize,
    em: f32,
) -> Option<f32> {
    let size = em * f32::from(editor_scale(style, level, em)) / 100.;
    style
        .heading_line_height(level, size)
        .map(|ratio| ratio * size)
}

pub(crate) fn heading_scale(level: usize) -> f32 {
    let nominal = match level {
        1 => 26.,
        2 => 23.,
        3 => 20.,
        4 => 18.,
        _ => 16.,
    };
    nominal / 16.
}

// A replacement block may have the same first line. Only restore a code
// fold if the hidden body and the opening fence still match too.
fn same_fold(a: &vault::ReadingLine, b: &vault::ReadingLine) -> bool {
    match (&a.code, &b.code) {
        (None, None) => true,
        (Some(old), Some(new)) => {
            old.info.fenced == new.info.fenced
                && old.info.language == new.info.language
                && old.info.contents == new.info.contents
        }
        _ => false,
    }
}

// Compare the complete source sequence before carrying folds across a change
// of line-break mode. Matching by path alone would alias repeated embeds.
pub(super) fn retain_reflow(old: &[vault::ReadingLine], new: &mut [vault::ReadingLine]) -> bool {
    if !old
        .iter()
        .chain(new.iter())
        .any(|l| l.layout.last_source_row.is_some())
    {
        return false;
    }
    fn expanded(
        rows: &[vault::ReadingLine],
    ) -> impl Iterator<Item = (usize, u32, &vault::ReadingLine)> {
        rows.iter().enumerate().flat_map(|(i, l)| {
            (l.source_row..=l.layout.last_source_row.unwrap_or(l.source_row))
                .map(move |row| (i, row, l))
        })
    }
    let mut before = expanded(old);
    let mut matched = Vec::with_capacity(new.len());
    for (_, row, b) in expanded(new) {
        let Some((index, original, a)) = before.next() else {
            return false;
        };
        if row != original
            || a.depth != b.depth
            || !matches!((&a.origin,&b.origin),(Some(x),Some(y)) if x.path==y.path && x.revision==y.revision)
        {
            return false;
        }
        if row == b.source_row {
            matched.push(index);
        }
    }
    if before.next().is_some() {
        return false;
    }
    for (b, index) in new.iter_mut().zip(matched) {
        let a = &old[index];
        if b.source_row != a.source_row {
            continue;
        }
        if a.layout.folded && b.layout.fold_end.is_some() && same_fold(a, b) {
            b.layout.folded = true;
        }
        if let (Some(first), Some(second)) = (&a.callout, &mut b.callout)
            && first.identifier == second.identifier
            && first.fold.is_some()
            && second.fold.is_some()
        {
            second.fold = first.fold;
        }
    }
    true
}

#[path = "fold_pairs.rs"]
mod matching;
pub(super) use matching::fold_pairs;

pub(super) fn retain_fold(a: &vault::ReadingLine, b: &mut vault::ReadingLine) {
    if a.layout.folded
        && b.layout.fold_end.is_some()
        && a.heading_level == b.heading_level
        && a.text == b.text
        && same_fold(a, b)
        && a.layout.list_depth == b.layout.list_depth
    {
        b.layout.folded = true;
    }
}

// Compute exclusive ends for callouts from their parent links, including
// non-collapsible intermediate callouts. Only foldable ancestors add a level.
pub(crate) fn levels(rows: &[vault::ReadingLine]) -> Vec<usize> {
    let mut depths: Vec<_> = (1..=rows.len()).collect();
    for (i, row) in rows.iter().enumerate().rev() {
        if let Some(parent) = row.parent_callout.filter(|&p| p < i) {
            depths[parent] = depths[parent].max(depths[i]);
        }
    }
    let mut open = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let end = row
            .layout
            .fold_end
            .or_else(|| row.callout.as_ref()?.fold.map(|_| depths[i]));
        depths[i] = 0;
        if let Some(end) = end {
            while open.last().is_some_and(|&e| e <= i || e < end) {
                open.pop();
            }
            depths[i] = open.len() + 1;
            open.push(end);
        }
    }
    depths
}

pub(crate) fn set_level(rows: &mut [vault::ReadingLine], depths: &[usize], level: usize) {
    for (row, &depth) in rows.iter_mut().zip(depths) {
        if row.layout.fold_end.is_some() {
            row.layout.folded = depth == level;
        }
        if let Some(fold) = row.callout.as_mut().and_then(|c| c.fold.as_mut()) {
            *fold = depth == level;
        }
    }
}

pub(crate) fn apply_command(rows: &mut [vault::ReadingLine], command: &Cmd) {
    match *command {
        Cmd::FoldAll(closed) => set_all(rows, closed),
        Cmd::FoldLevel(level) => set_level(rows, &levels(rows), level),
        _ => {}
    }
}

pub(crate) fn set_all(rows: &mut [vault::ReadingLine], closed: bool) {
    for r in rows {
        if r.layout.fold_end.is_some() {
            r.layout.folded = closed;
        }
        if let Some(fold) = r.callout.as_mut().and_then(|c| c.fold.as_mut()) {
            *fold = closed;
        }
    }
}

pub(crate) fn toggle_block(rows: &mut [vault::ReadingLine], index: usize, nested: bool) {
    if let Some(line) = rows.get(index) {
        set_block(rows, index, nested, !line.layout.folded);
    }
}

pub(crate) fn set_block(rows: &mut [vault::ReadingLine], index: usize, nested: bool, closed: bool) {
    if let Some(end) = rows.get(index).and_then(|line| line.layout.fold_end) {
        rows[index].layout.folded = closed;
        if nested && end > index + 1 && end <= rows.len() {
            set_all(&mut rows[index + 1..end], closed);
        }
    }
}

// Parent links remain valid across embedded fragments and non-foldable callouts.
// Avoid inferring ancestry from quotation depth or visible rows.
pub(crate) fn set_callout(
    rows: &mut [vault::ReadingLine],
    index: usize,
    nested: bool,
    closed: bool,
) -> bool {
    let Some(state) = rows
        .get_mut(index)
        .and_then(|r| r.callout.as_mut()?.fold.as_mut())
    else {
        return false;
    };
    *state = closed;
    if nested {
        let mut branch = vec![false; rows.len() - index];
        branch[0] = true;
        for (i, row) in rows.iter_mut().enumerate().skip(index + 1) {
            if row
                .parent_callout
                .is_some_and(|p| p >= index && p < i && branch[p - index])
            {
                branch[i - index] = true;
                set_all(std::slice::from_mut(row), closed);
            }
        }
    }
    true
}

// One click target includes the disclosure arrow and the actual list
// marker. A task checkbox is a separate control and never part of it.
pub(crate) fn gutter(
    desk: &Desk,
    line: &vault::ReadingLine,
    id: (&'static str, usize),
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let style = line.layout;
    let light = desk.appearance.light;
    let lang = desk.appearance.language;
    let marked =
        line.task.is_none() && !line.heading && line.code.is_none() && style.list_depth > 0;
    let arrow = div()
        .w(px(desk
            .appearance
            .theme_colors
            .tasks(light)
            .folding_offset(f32::from(desk.appearance.note_font()))
            .unwrap_or(17.)))
        .flex_none()
        .text_center()
        .text_color(if light { rgb(0x656571) } else { rgb(0xaaaab4) });
    let content = div()
        .flex()
        .flex_none()
        .items_center()
        .child(arrow.when(style.fold_end.is_some(), |d| {
            d.child(if style.folded { "▸" } else { "▾" })
        }))
        .when(marked, |d| {
            d.child(marker(style, light, desk.appearance.note_font()))
        });
    if style.fold_end.is_none() {
        return content;
    }
    let label = match (style.folded, marked && style.marker.is_some()) {
        (true, true) => lang.text("Развернуть пункт списка", "Expand list item"),
        (false, true) => lang.text("Свернуть пункт списка", "Collapse list item"),
        (true, false) => lang.text("Развернуть блок", "Expand block"),
        (false, false) => lang.text("Свернуть блок", "Collapse block"),
    };
    let hint = if style.folded {
        lang.text(
            "Shift+щелчок раскрывает всю ветку",
            "Shift-click to expand the entire branch",
        )
    } else {
        lang.text(
            "Shift+щелчок сворачивает всю ветку",
            "Shift-click to collapse the entire branch",
        )
    };
    div().flex_none().child(
        content
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .rounded_sm()
            .hover(|d| d.bg(rgba(0x88888830)))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
            .on_click(click),
    )
}

impl Desk {
    pub(super) fn block_gutter(
        &self,
        line: &vault::ReadingLine,
        index: usize,
        target: PaneTarget,
        cx: &Context<Self>,
    ) -> Div {
        let generation = self.generation(target).map(Arc::downgrade);
        gutter(
            self,
            line,
            ("list-fold", index),
            cx.listener(move |s, e: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if !generation
                    .as_ref()
                    .zip(s.generation(target))
                    .is_some_and(|(id, g)| id.ptr_eq(&Arc::downgrade(g)))
                {
                    return;
                }
                let rows = if target == PaneTarget::Active {
                    &mut s.page
                } else if let Some(p) = target.pane_mut(s) {
                    &mut p.page
                } else {
                    return;
                };
                toggle_block(rows, index, e.modifiers().shift);
                s.remember_reader_folds(target);
                if let Some(find) = s.pane_find(target) {
                    find.invalidate_layout();
                }
                cx.notify();
            }),
        )
    }
}
