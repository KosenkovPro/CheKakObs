use super::*;
use std::ops::Range;

// Shaping needs local UTF-8 offsets. Hit targets keep the card row's indices.
fn project(row: &vault::LiveRow, span: &Range<usize>) -> (vault::LiveRow, Vec<usize>, Vec<usize>) {
    let mut cell = vault::LiveRow {
        text: row.text[span.clone()].to_owned(),
        ..Default::default()
    };
    let local = |r: &Range<usize>| {
        let start = span.start.max(r.start);
        let end = span.end.min(r.end);
        (start < end).then(|| start - span.start..end - span.start)
    };
    let mut links = vec![];
    let mut markers = vec![];
    for (i, l) in row.links.iter().enumerate() {
        if let Some(range) = local(&l.range) {
            links.push(i);
            cell.links.push(vault::LiveLink { range, ..l.clone() });
        }
    }
    for (i, m) in row.markers.iter().enumerate() {
        if let Some(range) = local(&m.range) {
            markers.push(i);
            cell.markers.push(vault::LiveMarker { range, ..m.clone() });
        }
    }
    cell.assets.extend(
        row.assets
            .iter()
            .filter_map(|(r, a)| Some((local(r)?, a.clone()))),
    );
    cell.formats.extend(
        row.formats
            .iter()
            .filter_map(|(r, f)| Some((local(r)?, *f))),
    );
    (cell, links, markers)
}

// Measure each visible row once. The parser shares the alignment allocation
// across a table, including when a page starts in the middle of its body.
#[derive(Default)]
pub(super) struct Columns {
    pub end: usize,
    desired: Vec<Pixels>,
}

impl Columns {
    pub fn measure(
        rows: &[Arc<vault::LiveRow>],
        first: usize,
        table: &vault::ReadingRow,
        unit: Pixels,
        style: &TextStyle,
        light: bool,
        w: &Window,
    ) -> Self {
        let mut desired = vec![unit * 2.5; table.cells.len()];
        let mut end = first;
        for row in &rows[first..] {
            let Some(current) = &row.table else { break };
            if !Arc::ptr_eq(&current.original.align, &table.original.align) {
                break;
            }
            end += 1;
            if row.text.is_empty() {
                continue;
            }
            let mut base = style.clone();
            if current.original.row == current.original.header {
                base.font_weight = FontWeight::SEMIBOLD;
            }
            // Missing-link colors do not affect column widths.
            let runs = runs(
                row,
                base,
                light,
                None,
                f32::from(unit * 0.6),
                &mut Vec::new(),
            );
            reading::tables::measure_row(
                w.text_system(),
                &row.text,
                unit * 0.6,
                &runs,
                current,
                px(12.),
                &mut desired,
            );
        }
        Self { end, desired }
    }
}

pub(super) struct Band {
    pub row: usize,
    pub area: Bounds<Pixels>,
    pub base: Option<Rgba>,
    pub hover: Option<Rgba>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn layout(
    row: &vault::LiveRow,
    table: &vault::ReadingRow,
    columns: &Columns,
    unit: Pixels,
    anchor: Region,
    light: bool,
    index: Option<&Vault>,
    style: &TextStyle,
    images: &Images,
    w: &mut Window,
    lines: &mut Vec<(Point<Pixels>, WrappedLine, Pixels)>,
    regions: &mut Vec<Region>,
    placed: &mut Vec<Placed>,
    rules: &mut Vec<(Bounds<Pixels>, Rgba)>,
    bands: &mut Vec<Band>,
    patterns: &mut Vec<(Bounds<Pixels>, colors::Pattern)>,
) -> Pixels {
    let area = anchor.area;
    let lh = area.size.height;
    let inset = if table.original.list_columns == 0 {
        px(0.)
    } else {
        (unit * (0.45 * table.original.list_columns as f32 + 0.4)).min(area.size.width * 0.4)
    };
    let width = area.size.width - inset;
    let x = area.origin.x + inset;
    let mut y = area.origin.y;
    let header = table.original.header == table.original.row;
    let mut base = style.clone();
    let body = colors::color(
        light,
        "--text-normal",
        rgb(if light { 0x403e47 } else { 0xd2d0d7 }),
    );
    let palette = colors::TablePalette::row(light, &table.original);
    base.color = palette.text.unwrap_or(body).into();
    let border = palette
        .border
        .unwrap_or_else(|| rgb(if light { 0xb4a8cc } else { 0x685b80 }));
    let mut rule = |rect| rules.push((rect, border));
    if header {
        base.font_weight = FontWeight::SEMIBOLD;
    }
    if let Some(marker) = table.original.display_marker() {
        let run = base.to_run(marker.len());
        let font = (unit * 0.6).min(inset * 0.8 / marker.chars().count() as f32);
        if font >= px(1.)
            && let Ok(shaped) =
                w.text_system()
                    .shape_text(marker.to_owned().into(), font, &[run], None, None)
        {
            for line in shaped {
                let left = x - line.size(lh).width - inset * 0.12;
                if left >= area.origin.x {
                    lines.push((point(left, y + px(3.)), line, lh));
                }
            }
        }
    }
    let count = table.cells.len();
    let cols = count
        .min((f32::from(width) / (f32::from(unit) * 2.5)) as usize)
        .max(1);
    let desired: Vec<_> = (0..cols)
        .map(|i| {
            columns.desired[i..]
                .iter()
                .step_by(cols)
                .copied()
                .fold(px(0.), Pixels::max)
        })
        .collect();
    let edges = live_table::boundaries(&desired, width);
    for first in (0..count).step_by(cols) {
        let end = (first + cols).min(count);
        let mut bottom = y + lh + px(6.);
        for column in first..end {
            let span = &table.cells[column];
            if span.is_empty() {
                continue;
            }
            let slot = column - first;
            let col_width = edges[slot + 1] - edges[slot];
            let pad = px(5.).min(col_width * 0.15);
            let inner = (col_width - pad * 2.).max(px(1.));
            let left = x + edges[slot] + pad;
            let mut top = y + px(3.);
            let mut offset = span.start;
            // Each hard line has its own byte origin. Project the original
            // links, markers and inline assets before GPUI wraps that line.
            for part in row.text[span.clone()].split('\n') {
                let segment = offset..offset + part.len();
                offset = segment.end + 1;
                if part.is_empty() {
                    top += lh;
                    continue;
                }
                let (cell, links, markers) = project(row, &segment);
                let mut cell_patterns = Vec::new();
                let runs = runs(
                    &cell,
                    base.clone(),
                    light,
                    index,
                    f32::from(unit * 0.6),
                    &mut cell_patterns,
                );
                let Ok(shaped) = w.text_system().shape_text(
                    cell.text.clone().into(),
                    unit * 0.6,
                    &runs,
                    Some(inner),
                    None,
                ) else {
                    continue;
                };
                for mut line in shaped {
                    let before = placed.len();
                    if !cell.assets.is_empty() && line.len() == cell.text.len() {
                        place_inline(
                            &mut line,
                            &runs,
                            &cell,
                            images,
                            Bounds::new(point(left, top), size(inner, lh)),
                            w,
                            placed,
                        );
                    }
                    let spare = (inner - line.unwrapped_layout.width).max(px(0.));
                    let shift = match table.original.align[column] {
                        vault::ColumnAlignment::Right => spare,
                        vault::ColumnAlignment::Center => spare * 0.5,
                        _ => px(0.),
                    };
                    for (tile, _) in &mut placed[before..] {
                        tile.origin.x += shift;
                    }
                    let origin = point(left + shift, top);
                    for (item, area) in link_areas(&line, origin, lh, &cell) {
                        let item = match item {
                            Item::Link(i) => {
                                if let Some(Some(pattern)) = cell_patterns.get(i) {
                                    patterns.push((area, *pattern));
                                }
                                Item::Link(links[i])
                            }
                            Item::Marker(i) => Item::Marker(markers[i]),
                            _ => continue,
                        };
                        regions.push(Region {
                            item,
                            area,
                            ..anchor.clone()
                        });
                    }
                    top += line.size(lh).height;
                    lines.push((origin, line, lh));
                }
            }
            bottom = bottom.max(top + px(3.));
        }
        let height = bottom - y;
        for column in first..end {
            let slot = column - first;
            let left = x + edges[slot];
            let col_width = edges[slot + 1] - edges[slot];
            let area = Bounds::new(point(left, y), size(col_width, height));
            regions.push(Region {
                item: Item::Cell(column),
                area,
                ..anchor.clone()
            });
            let base = palette
                .cell(column)
                .or_else(|| header.then(|| rgb(if light { 0xebeaf1 } else { 0x1e1e23 })));
            if base.is_some() || palette.hover.is_some() {
                bands.push(Band {
                    row: anchor.row,
                    area,
                    base,
                    hover: palette.hover,
                });
            }
            rule(Bounds::new(point(left, y), size(px(1.), height)));
        }
        let span = edges[end - first];
        rule(Bounds::new(
            point(x + span - px(1.), y),
            size(px(1.), height),
        ));
        if header {
            rule(Bounds::new(point(x, y), size(span, px(1.))));
        }
        rule(Bounds::new(point(x, bottom - px(1.)), size(span, px(1.))));
        y = bottom;
    }
    y
}
