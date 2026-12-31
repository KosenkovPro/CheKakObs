//! Row backgrounds for Live Preview. The buffer index is shared, but the
//! fold state, editor geometry and source identity belong to the painted view.
type PanelSnapshot = (Arc<[Panel]>, Rope, bool);

use super::*;

// Reserve an em only for complete callout icons. The fold arrow is split
// from this range later. The source projection in core remains textual.
pub(super) fn reserve_icons(spans: &Spans, parts: &mut projection::Parts) {
    for (range, style) in spans {
        let LiveStyle::Callout {
            kind,
            glyph: Some(ch),
            ..
        } = style
        else {
            continue;
        };
        if *ch != vault::callout_icon(kind) {
            continue;
        }
        let at = parts.partition_point(|(p, _)| p.start < range.start);
        if let Some((r, glyph)) = parts.get_mut(at)
            && r == range
            && *glyph == Some(*ch)
        {
            *glyph = Some('\u{2003}');
        }
    }
}

pub(crate) struct IconSlot {
    pub row: usize,
    pub range: Range<usize>,
    pub icon: vault::theme_colors::CalloutIcon,
    pub color: Rgba,
}

impl IconSlot {
    pub(crate) fn paint(&self, locate: &dyn Fn(usize) -> Option<Bounds<Pixels>>, w: &mut Window) {
        let Some(start) = locate(self.range.start) else {
            return;
        };
        let height = start.size.height;
        let width = locate(self.range.end)
            .filter(|p| p.top() == start.top() && p.left() > start.left())
            .map_or(height * 0.65, |p| p.left() - start.left());
        let side = width.min(height * 0.82);
        let at = start.origin + point((width - side) * 0.5, (height - side) * 0.5);
        let area = Bounds::new(at, size(side, side));
        if let Some(image) = reading::callout_icons::image_for(&self.icon, self.color) {
            let _ = w.paint_image(area, area, Default::default(), image, 0, false);
        }
    }
}

pub(crate) struct Panel {
    rows: Range<usize>,
    header: usize,
    kind: &'static str,
    identifier: Arc<str>,
}

pub(super) fn index(spans: &Spans) -> Arc<[Panel]> {
    // The last styled marker on a nested row belongs to its innermost
    // callout. Several projected glyphs may share a single source row.
    let mut runs: Vec<Panel> = Vec::new();
    for (_, style) in spans.iter().rev() {
        let LiveStyle::Callout {
            row,
            header_row,
            kind,
            identifier,
            ..
        } = style
        else {
            continue;
        };
        if let Some(run) = runs.last_mut() {
            if run.rows.start == *row {
                continue;
            }
            if run.rows.start == row + 1 && run.header == *header_row {
                run.rows.start = *row;
                continue;
            }
        }
        runs.push(Panel {
            rows: *row..row + 1,
            header: *header_row,
            kind,
            identifier: identifier.clone(),
        });
    }
    runs.reverse();
    runs.into()
}

#[derive(Default)]
pub(crate) struct Layer(RefCell<Option<PanelSnapshot>>);

impl Layer {
    pub(crate) fn set(&self, panels: &Arc<[Panel]>, source: &Rope, light: bool) {
        *self.0.borrow_mut() =
            (!panels.is_empty()).then(|| (panels.clone(), source.clone(), light));
    }

    pub(crate) fn clear(&self) {
        self.0.borrow_mut().take();
    }

    pub(crate) fn current(&self, text: &Rope) -> bool {
        self.0
            .borrow()
            .as_ref()
            .is_some_and(|(_, source, _)| ropes_are_instances(text, source))
    }

    fn at(runs: &[Panel], line: usize) -> Option<&Panel> {
        let idx = runs.partition_point(|p| p.rows.end <= line);
        runs.get(idx).filter(|p| p.rows.contains(&line))
    }

    pub(crate) fn at_cursor(&self, editor: &EditorState) -> Option<serde_json::Value> {
        let state = self.0.borrow();
        let (runs, source, light) = state.as_ref()?;
        if editor.is_composing() || !ropes_are_instances(editor.text(), source) {
            return None;
        }
        let line = source.byte_to_line_idx(editor.cursor(), LineType::LF);
        let panel = Self::at(runs, line)?;
        let color = reading::callout_color(panel.kind, &panel.identifier, *light);
        let channel = |v: f32| (v * 255.).round() as u8;
        let border = colors::callout_border(*light, &panel.identifier, color, 16.);
        let map = editor.display_map();
        Some(serde_json::json!({
            "headerLine":panel.header+1,
            "firstLine":panel.rows.start+1,
            "lastLine":panel.rows.end,
            "identifier":(panel.identifier.len()<=64).then_some(panel.identifier.as_ref()),
            "kind":panel.kind,
            "icon":colors::callout_icon(*light,&panel.identifier,panel.kind).name(),
            "color":format!("#{:02x}{:02x}{:02x}",channel(color.r),channel(color.g),channel(color.b)),
            "borderOpacity":border.color.a,
            "folded":map.is_fold_candidate(panel.header).then(||map.is_folded_at(panel.header)),
        }))
    }

    pub(crate) fn paint(
        &self,
        line: usize,
        next: usize,
        area: Bounds<Pixels>,
        em: Pixels,
        w: &mut Window,
    ) {
        let state = self.0.borrow();
        let Some((runs, _, light)) = state.as_ref() else {
            return;
        };
        let Some(panel) = Self::at(runs, line) else {
            return;
        };
        let color = reading::callout_color(panel.kind, &panel.identifier, *light);
        let mut border = colors::callout_border(*light, &panel.identifier, color, f32::from(em))
            .row(line == panel.rows.start, next >= panel.rows.end);
        // Keep the shaped text and hit map unchanged. Unlike cards, a source
        // row has no extra padding for thick horizontal borders.
        let cap = f32::from(em) * 0.2;
        for side in &mut border.widths {
            *side = side.min(cap);
        }
        w.paint_quad(fill(area, Rgba { a: 0.10, ..color }));
        border.paint(area, w);
    }
}
