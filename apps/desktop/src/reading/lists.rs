use super::*;
use vault::ListMarker;

pub(crate) fn marker_label(style: vault::ReadingLayout) -> String {
    match style.marker {
        Some(ListMarker::Number(n)) => format!("{n}."),
        Some(ListMarker::Bullet) => ["•", "◦", "▪"][style.list_depth.saturating_sub(1) % 3].into(),
        None => String::new(),
    }
}

pub(crate) fn heading_size(level: usize) -> f32 {
    match level {
        1 => 26.,
        2 => 23.,
        3 => 20.,
        4 => 18.,
        _ => 16.,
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
        if a.layout.folded && b.layout.fold_end.is_some() {
            b.layout.folded = true;
        }
        if let (Some(first), Some(second)) = (&a.callout, &mut b.callout)
            && first.kind == second.kind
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
    pub(crate) fn fold_reading(&mut self, closed: bool, cx: &mut Context<Self>) {
        if !self.enabled(&Cmd::FoldAll(closed)) {
            return;
        }
        set_all(&mut self.page, closed);
        cx.notify();
    }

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
                        cx.notify();
                    })),
            );
        } else {
            gutter = gutter.child(toggle)
        }
        if line.task.is_none() && !line.heading {
            let label = marker_label(style);
            gutter = gutter.child(
                div()
                    .min_w(px(23.))
                    .pr_2()
                    .text_right()
                    .text_color(dim)
                    .child(label),
            );
        }
        gutter
    }
}
