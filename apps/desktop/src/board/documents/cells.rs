use super::*;
use vault::bases::{CellIcon, Cover, HtmlRun};

use std::sync::atomic::{AtomicUsize, Ordering};
const LINKS: usize = 4;
const THUMBNAILS: usize = 4;
const MAX_IMAGES: usize = 32;

#[derive(Default)]
pub(super) struct Cell {
    done: Option<bool>,
    icons: Vec<CellIcon>,
    runs: Vec<HtmlRun>,
    gallery: Option<(Arc<vault::bases::Table>, usize, usize)>,
    image_start: AtomicUsize,
    pub(super) links: Vec<vault::bases::CellLink>,
    // A background watch can retain this same Arc<Sample> during a click.
    // The immutable link list and its cursor expire together on reload.
    link_start: AtomicUsize,
}

impl Cell {
    pub(super) fn images(&self) -> &[String] {
        let Some((data, row, col)) = &self.gallery else {
            return &[];
        };
        &data.rows[*row].image_cells[col]
    }

    pub(super) fn image_range(&self) -> std::ops::Range<usize> {
        let start = self.image_start.load(Ordering::Relaxed);
        start..(start + THUMBNAILS).min(self.images().len())
    }

    fn load(data: &Arc<vault::bases::Table>, index: usize, col: usize) -> Self {
        let row = &data.rows[index];
        let value = &row.cells[col];
        // compact() replaces CR, LF and tab byte for byte. Never include
        // the synthetic ellipsis in a style span, icon or progress label.
        let end = value
            .char_indices()
            .nth(LABEL_LIMIT)
            .map_or(value.len(), |(i, _)| i);
        let mut cell = Self {
            done: row.checkbox(col),
            ..Self::default()
        };
        if row.image_cells.contains_key(&col) {
            cell.gallery = Some((data.clone(), index, col));
        }
        if !row.image_cells.contains_key(&col)
            && let Some(mut links) = row.link_cells.get(&col).cloned()
        {
            for link in &mut links {
                if link.label.chars().count() > LABEL_LIMIT
                    || link.label.contains(['\n', '\r', '\t'])
                {
                    link.label = compact(&link.label);
                }
            }
            cell.links = links;
        }
        if let Some(icons) = row.icon_cells.get(&col) {
            cell.icons = icons
                .iter()
                .filter(|i| i.start < i.end && i.end <= end && value.get(i.start..i.end).is_some())
                .take(32)
                .map(|i| CellIcon {
                    start: i.start,
                    end: i.end,
                    name: i.name,
                })
                .collect();
        }
        if let Some(runs) = row.html_cells.get(&col) {
            cell.runs = runs
                .iter()
                .filter_map(|run| {
                    if run.start >= end || (run.progress.is_some() && run.end > end) {
                        return None;
                    }
                    let mut clipped = run.clone();
                    clipped.end = clipped.end.min(end);
                    value
                        .get(clipped.start..clipped.end)
                        .filter(|s| !s.is_empty())?;
                    Some(clipped)
                })
                .collect();
        }
        cell
    }

    pub(super) fn link_range(&self) -> std::ops::Range<usize> {
        let start = self.link_start.load(Ordering::Relaxed);
        start..(start + LINKS).min(self.links.len())
    }

    pub(super) fn turn(&self, from: usize, to: usize) -> bool {
        self.links.len() > LINKS
            && to < self.links.len()
            && to.is_multiple_of(LINKS)
            && self
                .link_start
                .compare_exchange(from, to, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
    }

    fn plain(&self) -> bool {
        self.links.is_empty()
            && self.done.is_none()
            && self.icons.is_empty()
            && self.runs.is_empty()
            && self.images().is_empty()
    }

    pub(super) fn report(&self, row: usize, col: usize) -> Option<serde_json::Value> {
        (!self.plain()).then(|| {
            let range = self.link_range();
            let images = self.images();
            let page = self.image_range();
            serde_json::json!({
                "row":row,"column":col,"checked":self.done,"icons":self.icons,
                "html":self.runs,"images":&images[page.clone()],"moreImages":images.len()-page.end,
                "imageStart":page.start,"imagePageSize":THUMBNAILS,"imageTotal":images.len(),
                "links":&self.links[range.clone()],"moreLinks":self.links.len()-range.end,
                "linkStart":range.start,"linkTotal":self.links.len(),"linkPageSize":LINKS
            })
        })
    }
}

impl Sample {
    pub(super) fn styles(data: &Arc<vault::bases::Table>, offset: Offset) -> Vec<Vec<Cell>> {
        data.rows
            .iter()
            .enumerate()
            .skip(offset.row)
            .take(ROWS)
            .map(|(index, row)| {
                (offset.column..row.cells.len().min(offset.column + COLS))
                    .map(|col| Cell::load(data, index, col))
                    .collect()
            })
            .collect()
    }

    pub(super) fn queue_images(&self, priority: Option<&Cell>) {
        let mut paths = Vec::new();
        let mut add = |path: &String| {
            if paths.len() < MAX_IMAGES
                && !crate::bases::remote_image(path)
                && !paths.contains(path)
            {
                paths.push(path.clone());
            }
        };
        if let Some(cell) = priority {
            for index in cell.image_range() {
                add(&cell.images()[index]);
            }
        }
        for cover in self.covers.iter().flatten() {
            if let Cover::Image(path) = cover {
                add(path);
            }
        }
        for cell in self.cells.iter().flatten() {
            for index in cell.image_range() {
                add(&cell.images()[index]);
            }
        }
        *self.images.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(paths);
    }

    pub(super) fn turn_images(&self, row: usize, col: usize, from: usize, to: usize) -> bool {
        let Some(cell) = self.cells.get(row).and_then(|r| r.get(col)) else {
            return false;
        };
        let count = cell.images().len();
        if count <= THUMBNAILS
            || to >= count
            || !to.is_multiple_of(THUMBNAILS)
            || from == to
            || cell
                .image_start
                .compare_exchange(from, to, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            return false;
        }
        self.queue_images(Some(cell));
        true
    }

    pub(super) fn cell_report(&self) -> Vec<serde_json::Value> {
        self.cells
            .iter()
            .enumerate()
            .flat_map(|(r, row)| {
                row.iter()
                    .enumerate()
                    .filter_map(move |(c, cell)| cell.report(r, c))
            })
            .collect()
    }
}

impl Cell {
    pub(super) fn render(
        &self,
        desk: &Desk,
        text: &str,
        scale: f32,
        col: usize,
        button: impl Fn(Part, AnyElement) -> AnyElement,
    ) -> AnyElement {
        if self.links.len() > 1 {
            let mut strip = div().flex().min_w_0().max_w_full().overflow_hidden();
            let range = self.link_range();
            let pager = |to: usize, label: String| {
                div().flex_none().child(button(
                    Part::LinkPage(col, range.start, to),
                    div()
                        .px_1()
                        .text_color(desk.accent())
                        .child(label)
                        .into_any_element(),
                ))
            };
            if range.start > 0 {
                strip = strip.child(pager(range.start - LINKS, "‹".into()));
            }
            for i in range.clone() {
                let link = &self.links[i];
                let label = if link.label.is_empty() {
                    compact(&format!(
                        "{}{}",
                        link.path.rsplit('/').next().unwrap_or(&link.path),
                        link.fragment
                    ))
                } else {
                    link.label.clone()
                };
                let label = div()
                    .truncate()
                    .px_1()
                    .when(link.available, |d| d.text_color(desk.accent()))
                    .child(label);
                strip = strip.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(button(Part::Link(col, i), label.into_any_element())),
                );
            }
            if range.end < self.links.len() {
                strip = strip.child(pager(
                    range.end,
                    format!("+{} ›", self.links.len() - range.end),
                ));
            }
            return strip.into_any_element();
        }
        let content = self.content(desk, text, scale, col, &button);
        if let Some(link) = self.links.first() {
            let value = div()
                .min_w_0()
                .when(link.available, |d| d.text_color(desk.accent()))
                .child(content);
            button(Part::Link(col, 0), value.into_any_element())
        } else {
            content
        }
    }

    fn content(
        &self,
        desk: &Desk,
        text: &str,
        scale: f32,
        col: usize,
        button: impl Fn(Part, AnyElement) -> AnyElement,
    ) -> AnyElement {
        let font = 13. * scale;
        let images = self.images();
        if !images.is_empty() {
            let mut strip = div().min_w_0().flex().items_center().overflow_hidden();
            let range = self.image_range();
            let pager = |to: usize, label: &'static str| {
                div().flex_none().child(button(
                    Part::ImagePage(col, range.start, to),
                    div()
                        .px_1()
                        .text_color(desk.accent())
                        .child(label)
                        .into_any_element(),
                ))
            };
            if range.start > 0 {
                strip = strip.child(pager(range.start - THUMBNAILS, "‹"));
            }
            for i in range.clone() {
                let path = &images[i];
                let frame = div().size(px(19. * scale)).overflow_hidden().rounded_sm();
                let image = if crate::bases::remote_image(path) {
                    desk.remote_image_tile(frame, path)
                } else if let Some((data, _)) = desk.pictures.board_image(path) {
                    frame.child(img(data).size_full().object_fit(ObjectFit::Contain))
                } else {
                    frame.child(if desk.pictures.board_error(path).is_some() {
                        "!"
                    } else {
                        "…"
                    })
                };
                strip = strip.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .w(px(21. * scale))
                        .child(button(Part::Image(col, i), image.into_any_element())),
                );
            }
            if range.end < images.len() {
                strip = strip.child(pager(range.end, "›"));
            }
            return strip.into_any_element();
        }
        if !self.icons.is_empty() || !self.runs.is_empty() {
            return desk
                .formula_strip_scaled(
                    text,
                    &self.icons,
                    &self.runs,
                    desk.normal_text(),
                    15. * scale,
                    scale,
                )
                .id(("canvas-base-cell", col))
                .into_any_element();
        }
        if let Some(done) = self.done {
            return div()
                .id(("canvas-base-bool", col))
                .role(Role::Image)
                .aria_label(text.to_owned())
                .flex_none()
                .size(px(20. * scale))
                .child(crate::reading::task_box::icon(
                    done,
                    desk.appearance.light,
                    font,
                    None,
                ))
                .into_any_element();
        }
        div()
            .min_w_0()
            .truncate()
            .child(text.to_owned())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_cell_paging_rejects_stale_offsets_and_reports_exact_targets() {
        let cell = Cell {
            links: (0..9)
                .map(|i| vault::bases::CellLink {
                    available: true,
                    web: false,
                    path: "Путь#1.md".into(),
                    fragment: format!("#^b{i}"),
                    label: "Блок".into(),
                })
                .collect(),
            ..Default::default()
        };
        assert_eq!(cell.link_range(), 0..4);
        assert!(!cell.turn(0, 3));
        assert!(cell.turn(0, 4));
        assert!(!cell.turn(0, 8));
        assert_eq!(cell.link_range(), 4..8);
        let report = cell.report(1, 2).unwrap();
        assert_eq!(report["linkTotal"], 9);
        assert_eq!(report["linkStart"], 4);
        assert_eq!(report["moreLinks"], 1);
        assert_eq!(report["links"][0]["fragment"], "#^b4");
        assert_eq!(report["links"][0]["path"], "Путь#1.md");
        assert!(!cell.turn(4, 12));
        assert!(cell.turn(4, 8));
        assert_eq!(cell.link_range(), 8..9);
        assert_eq!(
            cell.report(1, 2).unwrap()["links"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(cell.turn(8, 0));
        assert_eq!(cell.link_range(), 0..4);
    }
}
