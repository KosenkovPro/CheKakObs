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
    style.indent.map_or(default, |v| v.pixels(em, 16., 0.).clamp(0., 64.))
}

pub(crate) fn spacing(style: vault::theme_colors::TaskStyle, em: f32) -> f32 {
    style.spacing.map_or(0., |v| v.pixels(em, 16., 0.).clamp(0., 48.))
}

pub(crate) fn gap(layout: vault::ReadingLayout, font: u8, light: bool) -> Pixels {
    px(if layout.marker.is_some() {
        spacing(colors::tasks(light), font as f32)
    } else { 0. })
}

pub(crate) fn indent(depth: usize, font: u8, light: bool) -> f32 {
    depth.saturating_sub(1).min(16) as f32 * step(colors::tasks(light), font as f32, STEP)
}

// A single decoration spans the entire row, including wrapped content. It does
// not take part in flex layout, text selection or the row's pointer handling.
pub(crate) fn guides(layout: vault::ReadingLayout, font: u8, light: bool) -> impl IntoElement {
    let stride = step(colors::tasks(light), font as f32, STEP);
    let count = if stride > 0. { layout.list_depth.saturating_sub(1).min(16) } else { 0 };
    let color = colors::color(light, "--indentation-guide-color",
        rgba(if light { 0x00000022 } else { 0xffffff24 }));
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let mut columns = layout.plain_guides;
            while columns != 0 {
                let at = columns.trailing_zeros();
                columns &= columns - 1;
                let left = bounds.left() + px(15. + at as f32 * f32::from(font) * 0.45);
                w.paint_quad(fill(Bounds::new(point(left, bounds.top()), size(px(1.), bounds.size.height)), color));
            }
            for level in 0..count {
                let left = bounds.left() + px(32. + stride * level as f32);
                w.paint_quad(fill(Bounds::new(point(left, bounds.top()), size(px(1.), bounds.size.height)), color));
            }
        },
    )
    .absolute()
    .left(px(-indent(layout.list_depth, font, light) - plain_indent(layout, font)))
    .right_0()
    .top_0()
    .bottom_0()
}

mod bullet;
pub(crate) use bullet::{Bullet, bullet};

pub(crate) fn marker(style: vault::ReadingLayout, light: bool, font: u8) -> Div {
    let normal = colors::list_marker(light, style.folded);
    let hover = colors::color(light, "--list-marker-color-hover", normal);
    if matches!(style.marker, Some(ListMarker::Bullet))
        && let Some(dot) = bullet(colors::tasks(light), font as f32)
    {
        return dot.render(font as f32, normal, hover);
    }
    div()
        .min_w(px(STEP))
        .flex_none()
        .pr_2()
        .text_right()
        .text_color(normal)
        .hover(move |el| el.text_color(hover))
        .child(marker_label(style, light))
}

pub(crate) fn marker_label(style: vault::ReadingLayout, light: bool) -> String {
    match style.marker {
        Some(ListMarker::Number(n)) => colors::tasks(light).numbering.map_or_else(|| format!("{n}."), |v| v.label(n)),
        Some(ListMarker::Bullet) => vault::list_bullet(style.list_depth).to_string(),
        None => String::new(),
    }
}

pub(crate) fn heading_size(level: usize, font: u8) -> f32 {
    heading_scale(level) * f32::from(font)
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
            old.info.start == new.info.start
                && old.info.fenced == new.info.fenced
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

pub(super) fn retain(old: &[vault::ReadingLine], new: &mut [vault::ReadingLine]) {
    // A row number alone is not unique when several notes are transcluded.
    for (a, b) in old.iter().zip(new) {
        if a.layout.folded
            && b.layout.fold_end.is_some()
            && a.source_row == b.source_row
            && a.depth == b.depth
            && a.heading_level == b.heading_level
            && a.text == b.text
            && same_fold(a, b)
            && a.layout.list_depth == b.layout.list_depth
            && a.origin
                .as_ref()
                .zip(b.origin.as_ref())
                .is_some_and(|(x, y)| x.path == y.path)
        {
            b.layout.folded = true;
        }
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
        let end = if nested { end } else { index + 1 };
        for child in &mut rows[index..end] {
            if child.layout.fold_end.is_some() {
                child.layout.folded = closed;
            }
        }
    }
}

impl Desk {
    pub(super) fn block_gutter(
        &self,
        line: &vault::ReadingLine,
        index: usize,
        target: PaneTarget,
        cx: &Context<Self>,
    ) -> Div {
        let style = line.layout;
        let mut gutter = div().flex().flex_none().items_center();
        let dim = if self.appearance.light {
            rgb(0x656571)
        } else {
            rgb(0xaaaab4)
        };
        let toggle = div().w(px(17.)).text_center().text_color(dim);
        if style.fold_end.is_some() {
            let generation = self.generation(target).map(Arc::downgrade);
            gutter = gutter.child(
                toggle
                    .id(("list-fold", index))
                    .cursor_pointer()
                    .rounded_sm()
                    .hover(|d| d.bg(rgba(0x88888830)))
                    .child(if style.folded { "▸" } else { "▾" })
                    .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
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
                    })),
            );
        } else {
            gutter = gutter.child(toggle)
        }
        if line.task.is_none() && !line.heading && style.list_depth > 0 {
            gutter = gutter.child(marker(style, self.appearance.light, self.appearance.font));
        }
        gutter
    }
}
