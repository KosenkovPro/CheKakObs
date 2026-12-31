use super::*;
use vault::bases::{CellIcon, Cover, HtmlRun, Row};

const THUMBNAILS: usize = 4;
const MAX_IMAGES: usize = 32;

#[derive(Default)]
pub(super) struct Cell {
    done: Option<bool>,
    icons: Vec<CellIcon>,
    runs: Vec<HtmlRun>,
    pub(super) images: Vec<String>,
    more: usize,
    pub(super) links: Vec<vault::bases::CellLink>,
    more_links: usize,
}

impl Cell {
    pub(super) fn load(row: &Row, col: usize, queue: &mut Vec<String>) -> Self {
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
        if let Some(paths) = row.image_cells.get(&col) {
            for path in paths.iter().take(THUMBNAILS) {
                if !queue.contains(path) {
                    if queue.len() == MAX_IMAGES {
                        break;
                    }
                    queue.push(path.clone());
                }
                cell.images.push(path.clone());
            }
            cell.more = paths.len() - cell.images.len();
        }
        if !row.image_cells.contains_key(&col)
            && let Some(links) = row.link_cells.get(&col)
        {
            cell.links = links
                .iter()
                .take(4)
                .map(|link| {
                    let mut item = link.clone();
                    item.label = compact(&item.label);
                    item
                })
                .collect();
            cell.more_links = links.len() - cell.links.len();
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

    fn plain(&self) -> bool {
        self.links.is_empty()
            && self.done.is_none()
            && self.icons.is_empty()
            && self.runs.is_empty()
            && self.images.is_empty()
            && self.more == 0
    }

    pub(super) fn report(&self, row: usize, col: usize) -> Option<serde_json::Value> {
        (!self.plain()).then(|| {
            serde_json::json!({
                "row":row,"column":col,"checked":self.done,"icons":self.icons,
                "html":self.runs,"images":self.images,"moreImages":self.more,
                "links":self.links,"moreLinks":self.more_links
            })
        })
    }
}

impl Sample {
    pub(super) fn styles(table: &vault::bases::Table) -> (Vec<Vec<Cell>>, Arc<Vec<String>>) {
        let mut paths = Vec::new();
        for row in table.rows.iter().take(ROWS) {
            if let Some(Cover::Image(path)) = &row.cover
                && !paths.contains(path)
            {
                paths.push(path.clone());
            }
        }
        let styles = table
            .rows
            .iter()
            .take(ROWS)
            .map(|row| {
                (0..row.cells.len().min(COLS))
                    .map(|col| Cell::load(row, col, &mut paths))
                    .collect()
            })
            .collect();
        (styles, Arc::new(paths))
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
            for (i, link) in self.links.iter().enumerate() {
                let label = if link.label.is_empty() {
                    compact(link.path.rsplit('/').next().unwrap_or(&link.path))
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
            if self.more_links > 0 {
                strip = strip.child(format!("+{}", self.more_links));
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
        if !self.images.is_empty() {
            let mut strip = div().min_w_0().flex().items_center().overflow_hidden();
            for (i, path) in self.images.iter().enumerate() {
                let frame = div().size(px(19. * scale)).overflow_hidden().rounded_sm();
                let image = if let Some((data, _)) = desk.pictures.board_image(path) {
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
                        .flex_none()
                        .w(px(21. * scale))
                        .child(button(Part::Image(col, i), image.into_any_element())),
                );
            }
            if self.more > 0 {
                strip = strip.child(format!("+{}", self.more));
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
