//! The extension sends plain tab-separated cells. Generate all Markdown
//! syntax here, after checking the complete shape and every UTF-8 link range.
use super::{ClipLink, ClipMark, Result, inline_clip};

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Align {
    Left,
    Center,
    Right,
}

const BAD: &str = "Проверьте строки, столбцы и границы ссылок в таблице вырезки";

// Called only after render has validated every row, cell and link range.
pub(super) fn csv(text: &str) -> std::sync::Arc<[u8]> {
    let mut out = String::from("\u{feff}");
    for (row, line) in text.split('\n').enumerate() {
        if row != 0 {
            out.push_str("\r\n");
        }
        for (col, value) in line.split('\t').enumerate() {
            if col != 0 {
                out.push(',');
            }
            crate::bases::write_spreadsheet_cell(&mut out, value, true);
        }
    }
    out.into_bytes().into()
}

pub(super) fn render(
    text: &str,
    links: Vec<ClipLink>,
    marks: Vec<ClipMark>,
    align: &[Option<Align>],
    header: bool,
    md: &mut String,
) -> Result<()> {
    let width = text
        .split('\n')
        .next()
        .unwrap_or_default()
        .split('\t')
        .count();
    if width > 128 || (!align.is_empty() && align.len() != width) || text.contains('\r') {
        return Err(BAD.into());
    }
    let separator = |md: &mut String| {
        md.push('\n');
        md.push('|');
        for column in 0..width {
            md.push_str(match align.get(column).and_then(Option::as_ref) {
                Some(Align::Left) => " :--- |",
                Some(Align::Right) => " ---: |",
                Some(Align::Center) => " :---: |",
                None => " --- |",
            });
        }
    };
    if !header {
        md.push('|');
        for _ in 0..width {
            md.push_str("  |");
        }
        separator(md);
    }
    let mut links = links.into_iter().peekable();
    let mut marks = marks.into_iter().peekable();
    let mut offset = 0;
    for (row, line) in text.split('\n').enumerate() {
        if row >= 10_000 || (row + 1) * width > 262_144 || line.split('\t').count() != width {
            return Err(BAD.into());
        }
        if row != 0 || !header {
            md.push('\n');
        }
        md.push('|');
        for cell in line.split('\t') {
            let end = offset + cell.len();
            let mut selected = Vec::new();
            while links.peek().is_some_and(|link| link.start <= end) {
                let mut link = links.next().ok_or(BAD)?;
                if link.start < offset || link.end > end || link.start >= link.end {
                    return Err(BAD.into());
                }
                link.start -= offset;
                link.end -= offset;
                selected.push(link);
            }
            md.push(' ');
            let mut styles = Vec::new();
            while marks.peek().is_some_and(|mark| mark.start <= end) {
                let mut mark = marks.next().ok_or(BAD)?;
                if mark.start < offset || mark.end > end || mark.start >= mark.end {
                    return Err(BAD.into());
                }
                mark.start -= offset;
                mark.end -= offset;
                styles.push(mark);
            }
            inline_clip(cell, selected, styles, md)?;
            md.push_str(" |");
            offset = end + 1;
        }
        if row == 0 && header {
            separator(md);
        }
        if md.len() > 2_000_000 {
            return Err("Таблица превышает 2 МБ".into());
        }
    }
    if links.next().is_some() || marks.next().is_some() {
        return Err(BAD.into());
    }
    Ok(())
}
