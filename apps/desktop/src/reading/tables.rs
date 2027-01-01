use super::*;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

/// Owned by one rendered page. The same source can occur several times at
/// different nesting depths. Rows of a group share one set of measured tracks.
#[derive(Default)]
pub(crate) struct Cache {
    entries: RefCell<BTreeMap<usize, Columns>>,
}

#[derive(Clone)]
pub(crate) struct Columns {
    font: Pixels,
    generation: u64,
    fixed: bool,
    desired: Rc<[Pixels]>,
    tracks: Rc<RefCell<Tracks>>,
    leader: bool,
}

struct Tracks {
    available: Pixels,
    widths: Rc<[f32]>,
}

/// Cell ranges are byte offsets in the entire rendered row. A hard break
/// resets GPUI's glyph offsets, while soft wraps are decided after measuring.
pub(crate) fn measure_row(
    system: &gpui::WindowTextSystem,
    text: &str,
    font: Pixels,
    runs: &[TextRun],
    table: &vault::ReadingRow,
    padding: Pixels,
    desired: &mut [Pixels],
) {
    if !text.contains('\n') {
        let layout = system.layout_line(text, font, runs, None);
        for (cell, need) in table.cells.iter().zip(desired) {
            let width = layout.x_for_index(cell.end) - layout.x_for_index(cell.start);
            *need = (*need).max(width + padding);
        }
        return;
    }
    let Ok(lines) = system.shape_text(text.to_owned().into(), font, runs, None, None) else {
        return;
    };
    let mut offset = 0;
    for line in lines {
        let end = offset + line.len();
        let first = table.cells.partition_point(|cell| cell.end <= offset);
        for (cell, need) in table.cells.iter().zip(desired.iter_mut()).skip(first) {
            if cell.start >= end {
                break;
            }
            let start = cell.start.saturating_sub(offset);
            let stop = cell.end.min(end) - offset;
            let layout = &line.unwrapped_layout;
            let width = layout.x_for_index(stop) - layout.x_for_index(start);
            *need = (*need).max(width + padding);
        }
        offset = end + 1;
    }
}

impl Cache {
    pub(crate) fn columns(
        &self,
        desk: &Desk,
        lines: &[vault::ReadingLine],
        i: usize,
        table: &vault::ReadingRow,
        cx: &App,
    ) -> Columns {
        let font = px(desk.appearance.note_font() as f32);
        let family = crate::fonts::note(desk.appearance.mono);
        let generation = crate::fonts::generation();
        let fixed = desk.appearance.mono;
        let mut entries = self.entries.borrow_mut();
        if let Some(columns) = entries
            .get(&i)
            .filter(|c| c.font == font && c.generation == generation && c.fixed == fixed)
        {
            return columns.clone();
        }
        let same = |line: &vault::ReadingLine| {
            line.table
                .as_ref()
                .is_some_and(|t| Arc::ptr_eq(&t.original.align, &table.original.align))
        };
        let mut first = i;
        while first > 0 && same(&lines[first - 1]) {
            first -= 1;
        }
        let mut end = first;
        let mut desired = vec![font * 3.5; table.cells.len()];
        let system = gpui::WindowTextSystem::new(cx.text_system().clone());
        let mut base = TextStyle {
            font_family: family.into(),
            font_fallbacks: Some(crate::fonts::Family::body(fixed).fallbacks()),
            ..TextStyle::default()
        };
        for line in lines[first..].iter().take_while(|line| same(line)) {
            end += 1;
            let current = line.table.as_ref().unwrap();
            if line.text.is_empty() {
                continue;
            }
            base.font_weight = if current.original.header == current.original.row {
                FontWeight(colors::tasks(desk.appearance.light).semibold_weight())
            } else {
                FontWeight(colors::tasks(desk.appearance.light).body_weight())
            };
            let mut runs = Vec::new();
            let mut at = 0;
            let emphasis = line.formats.iter().map(|(r, f)| {
                (
                    r.clone(),
                    format_with_weight(*f, desk.appearance.light, base.font_weight),
                )
            });
            for (r, style) in combine_highlights(emphasis, std::iter::empty()) {
                if at < r.start {
                    runs.push(base.to_run(r.start - at));
                }
                runs.push(base.clone().highlight(style).to_run(r.len()));
                at = r.end;
            }
            if at < line.text.len() {
                runs.push(base.to_run(line.text.len() - at));
            }
            inline_code::apply(&mut runs, &line.formats, line.text.len());
            measure_row(
                &system,
                &line.text,
                font,
                &runs,
                current,
                px(20.),
                &mut desired,
            );
        }
        let mut columns = Columns {
            font,
            generation,
            fixed,
            desired: desired.into(),
            tracks: Rc::new(RefCell::new(Tracks {
                available: px(0.),
                widths: vec![1. / table.cells.len() as f32; table.cells.len()].into(),
            })),
            leader: false,
        };
        for index in first..end {
            columns.leader = index == first;
            entries.insert(index, columns.clone());
        }
        entries[&i].clone()
    }
}

impl Columns {
    // A paged preview can start in the middle of a table, without its header.
    pub(crate) fn on_page(mut self, first: bool) -> Self {
        self.leader |= first;
        self
    }

    pub(super) fn widths(&self) -> Rc<[f32]> {
        self.tracks.borrow().widths.clone()
    }

    fn fit(&self, width: Pixels) -> Rc<[f32]> {
        // Keep a useful minimum for each cell. On narrow panels repeat the
        // same track widths on subsequent bands of the same logical row.
        let count =
            ((f32::from(width) / f32::from(self.font * 3.5)) as usize).clamp(1, self.desired.len());
        let mut tracks = vec![px(0.); count];
        for (j, &want) in self.desired.iter().enumerate() {
            tracks[j % count] = tracks[j % count].max(want);
        }
        let edges = crate::live_table::boundaries(&tracks, width);
        edges
            .windows(2)
            .map(|p| f32::from(p[1] - p[0]) / f32::from(width))
            .collect()
    }

    pub(super) fn observe(&self, grid: Div) -> Div {
        if !self.leader {
            return grid;
        }
        let columns = self.clone();
        div()
            .w_full()
            .min_w_0()
            .child(grid)
            .on_children_prepainted(move |children, w, _| {
                let Some(rect) = children.first() else { return };
                let width = rect.size.width - px(1.);
                let mut tracks = columns.tracks.borrow_mut();
                if width > px(0.) && (width - tracks.available).abs() > px(0.5) {
                    tracks.available = width;
                    let widths = columns.fit(width);
                    if widths != tracks.widths {
                        tracks.widths = widths;
                        w.on_next_frame(|w, _| w.refresh());
                    }
                }
            })
    }
}
