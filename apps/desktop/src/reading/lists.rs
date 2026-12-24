use super::*;
use vault::ListMarker;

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

impl Desk {
    pub(crate) fn fold_reading(&mut self, closed: bool, cx: &mut Context<Self>) {
        if !self.enabled(&Cmd::FoldAll(closed)) {
            return;
        }
        for r in &mut self.page {
            if r.layout.fold_end.is_some() {
                r.layout.folded = closed;
            }
            if let Some(fold) = r.callout.as_mut().and_then(|c| c.fold.as_mut()) {
                *fold = closed;
            }
        }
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
                        if let Some(line) = rows.get(index)
                            && let Some(end) = line.layout.fold_end
                        {
                            let closed = !line.layout.folded;
                            let end = if e.modifiers().shift { end } else { index + 1 };
                            for child in &mut rows[index..end] {
                                if child.layout.fold_end.is_some() {
                                    child.layout.folded = closed;
                                }
                            }
                            cx.notify()
                        }
                    })),
            );
        } else {
            gutter = gutter.child(toggle)
        }
        if line.task.is_none() && !line.heading {
            let label = match style.marker {
                Some(ListMarker::Number(n)) => format!("{n}."),
                Some(ListMarker::Bullet) => {
                    ["•", "◦", "▪"][style.list_depth.saturating_sub(1) % 3].into()
                }
                None => String::new(),
            };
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
