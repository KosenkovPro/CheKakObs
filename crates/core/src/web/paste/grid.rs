//! Flatten HTML row groups without shifting later values into merged cells.
use super::{BAD, LIMIT, Result};
const WIDTH: usize = 128;
const MAX_SLOTS: usize = 262_144;

#[derive(Default)]
pub(super) struct Row {
    pub cells: Vec<Cell>,
    pub group_end: bool,
}

#[derive(Default)]
pub(super) struct Cell {
    pub text: String,
    pub across: usize,
    pub down: usize,
    pub alignment: Option<&'static str>,
}

impl Cell {
    pub fn from_attrs(attr: impl Fn(&str) -> Option<String>) -> Option<Self> {
        fn count(value: Option<String>) -> Option<usize> {
            let Some(value) = value else { return Some(1) };
            let value = value.trim();
            if !value.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            value.parse().ok()
        }
        let across = count(attr("colspan"))?;
        let down = count(attr("rowspan"))?;
        if !(1..=WIDTH).contains(&across) || down > 65534 {
            return None;
        }
        let align = attr("style")
            .and_then(|style| {
                style
                    .split(';')
                    .filter_map(|s| s.split_once(':'))
                    .filter(|(k, _)| k.trim().eq_ignore_ascii_case("text-align"))
                    .map(|(_, v)| v.trim().to_ascii_lowercase())
                    .next_back()
            })
            .or_else(|| attr("align").map(|v| v.trim().to_ascii_lowercase()));
        let alignment = match align.as_deref() {
            Some("left") => Some(":---"),
            Some("right") => Some("---:"),
            Some("center") => Some(":---:"),
            _ => None,
        };
        Some(Self {
            across,
            down,
            alignment,
            ..Default::default()
        })
    }
}

pub(super) struct Rendered {
    pub markdown: String,
    pub tsv: String,
}

pub(super) fn render(rows: &[Row]) -> Result<Rendered> {
    let mut grid = Vec::new();
    let mut alignment = [None; WIDTH];
    let mut width = 0;
    for group in rows.split_inclusive(|r| r.group_end) {
        // Exclusive row index through which a column is occupied.
        let mut occupied = [0; WIDTH];
        for (y, row) in group.iter().enumerate() {
            let mut line = Vec::new();
            let mut x = 0;
            for cell in &row.cells {
                while x < WIDTH && occupied[x] > y {
                    x += 1;
                }
                let end = x + cell.across;
                if end > WIDTH || occupied[x..end].iter().any(|&until| until > y) {
                    return Err(BAD.into());
                }
                width = width.max(end);
                if width.saturating_mul(rows.len()) > MAX_SLOTS {
                    return Err(BAD.into());
                }
                // A zero rowspan extends to the end of this row group only.
                let until = if cell.down == 0 {
                    group.len()
                } else {
                    (y + cell.down).min(group.len())
                };
                occupied[x..end].fill(until);
                if cell.across == 1 && alignment[x].is_none() {
                    alignment[x] = cell.alignment;
                }
                line.resize(end, "");
                line[x] = cell.text.as_str();
                x = end;
            }
            grid.push(line);
        }
    }
    if width == 0 {
        return Err(BAD.into());
    }
    let mut markdown = String::new();
    let mut tsv = String::new();
    for (i, mut line) in grid.into_iter().enumerate() {
        line.resize(width, "");
        if i > 0 {
            tsv.push('\n');
        }
        markdown.push('|');
        for (x, cell) in line.into_iter().enumerate() {
            if x > 0 {
                tsv.push('\t');
            }
            crate::append_tsv_cell(&mut tsv, cell)?;
            markdown.push(' ');
            markdown.push_str(cell);
            markdown.push_str(" |");
        }
        markdown.push('\n');
        if i == 0 {
            markdown.push('|');
            for align in &alignment[..width] {
                markdown.push(' ');
                markdown.push_str(align.unwrap_or("---"));
                markdown.push_str(" |");
            }
            markdown.push('\n');
        }
        if markdown.len() > 2 * LIMIT || tsv.len() > 4 * LIMIT {
            return Err(BAD.into());
        }
    }
    if tsv.is_empty() || tsv.ends_with('\n') {
        tsv.push('\n');
    }
    Ok(Rendered { markdown, tsv })
}
