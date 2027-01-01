use super::*;
use crate::bases::compact::{EmptyLanes, Grid};
use card::{Destination, Navigation};
use vault::bases::{Cover, Marker, Presentation};
mod covers;

pub(crate) struct Snapshot {
    pub revision: String,
    pub index: usize,
    pub name: String,
    pub style: Presentation,
    pub widths: Vec<f32>,
    pub group_label: Option<String>,
    pub empty_lanes: EmptyLanes,
    pub summaries: std::collections::BTreeMap<usize, Vec<String>>,
    covers: covers::Covers,
    pub random_sample: Option<String>,
    pub presentation: &'static str,
    pub total: usize,
    pub skipped: usize,
    pub incomplete_yaml: usize,
    pub incomplete_backlinks: usize,
    pub headers: Vec<String>,
    pub(super) rows: Vec<Item>,
}

use vault::bases::CellLink;

pub(super) fn cell_destination(link: &CellLink) -> Destination {
    if link.web {
        Destination::Web {
            url: link.path.clone(),
            agent: false,
        }
    } else {
        Destination::Resolved(link.path.clone(), link.fragment.clone())
    }
}

fn destination(link: &CellLink) -> Option<Destination> {
    link.available.then(|| cell_destination(link))
}

pub(super) struct Item {
    links: std::collections::BTreeMap<usize, Vec<CellLink>>,
    pub path: String,
    pub cells: Vec<String>,
    pub group: Option<String>,
    pub group_icons: Vec<vault::bases::CellIcon>,
    pub group_html: Vec<vault::bases::HtmlRun>,
    pub html: std::collections::BTreeMap<usize, Vec<vault::bases::HtmlRun>>,
    pub range: Option<std::ops::Range<usize>>,
    pub available: bool,
    pub cover: Option<Cover>,
    pub images: std::collections::BTreeMap<usize, Vec<String>>,
    pub icons: std::collections::BTreeMap<usize, Vec<vault::bases::CellIcon>>,
}

impl Item {
    pub fn cell_targets(&self) -> impl Iterator<Item = (usize, usize, &CellLink)> {
        self.links
            .iter()
            .flat_map(|(&col, links)| links.iter().map(move |link| (col, link)))
            .enumerate()
            .map(|(n, (col, link))| (n + 1, col, link))
    }

    pub fn destination_at(&self, index: usize) -> Option<Destination> {
        if index == 0 {
            return self.destination();
        }
        self.cell_targets()
            .find(|&(n, _, _)| n == index)
            .and_then(|(_, _, link)| destination(link))
    }
    pub fn destination(&self) -> Option<Destination> {
        self.available
            .then(|| Destination::Target(PreviewTarget::File(self.path.clone(), None)))
    }
}

impl Desk {
    pub(crate) fn previewable_file(&self, path: &str) -> bool {
        self.v.can_preview(path)
            || (self.workspace.bases && self.v.is_base(path))
            || (self.workspace.canvas && self.v.is_board(path))
    }

    pub(super) fn base_request(
        &self,
        target: &PreviewTarget,
    ) -> Option<vault::Result<(String, usize, Option<String>)>> {
        let (path, name) = match target {
            PreviewTarget::File(path, _) if self.v.is_base(path) => (path.clone(), None),
            PreviewTarget::BaseView(path, _, name) => (path.clone(), name.clone()),
            PreviewTarget::Fragment(path, part) if self.v.is_base(path) => {
                match vault::bases::view_fragment(part) {
                    Ok(name) => (path.clone(), name),
                    Err(message) => return Some(Err(message)),
                }
            }
            PreviewTarget::Link(from, link) => {
                let path = match self.v.base_target(from, link)? {
                    Ok(p) => p,
                    Err(e) => return Some(Err(e)),
                };
                match vault::bases::view_fragment(link) {
                    Ok(name) => (path, name),
                    Err(e) => return Some(Err(e)),
                }
            }
            _ => return None,
        };
        if !self.workspace.bases {
            return Some(Err(self
                .appearance
                .language
                .text("Включите модуль «Базы»", "Enable the Bases plugin")
                .into()));
        }
        if let PreviewTarget::BaseView(_, index, _) = target {
            return Some(Ok((path, *index, name)));
        }
        let index = self
            .base
            .as_ref()
            .filter(|v| v.path == path)
            .map(|v| v.index)
            .or_else(|| self.bases.iter().find(|b| b.path == path).map(|b| b.view))
            .unwrap_or(0);
        Some(Ok((path, index, name)))
    }

    pub(super) fn base_card(&self, base: &Snapshot, pages: &pages::Pages, nav: &Navigation) -> Div {
        let lang = self.appearance.language;
        let mut body = div().flex().flex_col().gap_1().text_sm();
        let kind = match base.presentation {
            "kanban" => lang.text("Канбан", "Kanban"),
            "cards" => lang.text("Карточки", "Cards"),
            "list" => lang.text("Список", "List"),
            _ => lang.text("Таблица", "Table"),
        };
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(self.muted_text())
                .child(self.glyph(
                    if base.presentation == "kanban" {
                        Icon::SelectColumns
                    } else {
                        Icon::Table
                    },
                    14.,
                ))
                .child(format!(
                    "{kind} · {} · {}",
                    base.total,
                    lang.text("Сохранённые данные", "Saved data")
                )),
        );
        if base.skipped + base.incomplete_yaml + base.incomplete_backlinks > 0 {
            body = body.child(
                div()
                    .text_xs()
                    .child(lang.text("Часть данных недоступна", "Some data unavailable")),
            );
        }
        if base.total == 0 && base.summaries.is_empty() && base.empty_lanes.is_empty() {
            return body.child(
                div()
                    .py_2()
                    .child(lang.text("Нет результатов", "No results")),
            );
        }
        let lane = match base.style {
            Presentation::Cards { width, .. } if base.presentation == "kanban" => Some(width),
            _ => None,
        };
        let cards = matches!(base.style, Presentation::Cards { .. });
        let table = matches!(base.style, Presentation::Table);
        let width = base.widths.iter().sum::<f32>();
        // The scroll handle measures its immediate child. Keep the table's
        // full width here as well as on the inner grid.
        if table {
            body = body.w(px(width)).min_w_full().flex_none();
        }
        let mut grid = div()
            .flex_none()
            .flex()
            .when(cards && lane.is_none(), |d| {
                d.w_full().flex_wrap().items_start().content_start().gap_2()
            })
            .when(!cards, |d| d.flex_col())
            .when(table, |d| d.w(px(width)));
        if table {
            let headings = div()
                .flex()
                .flex_none()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .bg(self.selected())
                .children(base.headers.iter().zip(&base.widths).map(|(key, width)| {
                    div()
                        .w(px(*width))
                        .px_2()
                        .py_1()
                        .flex_none()
                        .truncate()
                        .border_r_1()
                        .border_color(self.chrome_line())
                        .child(key.clone())
                }));
            grid = grid.child(headings);
        }
        let summary = |cells: &[String]| {
            let mut line = div()
                .flex()
                .flex_none()
                .w_full()
                .text_xs()
                .bg(self.selected())
                .when(!table, |d| d.flex_wrap().gap_1());
            for (n, value) in cells.iter().enumerate() {
                if !table && value.is_empty() {
                    continue;
                }
                let label = crate::bases::summary_text(value, lang);
                let text = if table {
                    label
                } else {
                    format!("{} · {label}", base.headers[n])
                };
                line = line.child(
                    div()
                        .flex_none()
                        .max_w_full()
                        .px_2()
                        .py_1()
                        .truncate()
                        .when(table, |d| {
                            d.w(px(base.widths[n]))
                                .border_r_1()
                                .border_color(self.chrome_line())
                        })
                        .child(text),
                );
            }
            line
        };
        let mut grid = Grid::new(grid, lane, 8., &base.empty_lanes);
        let first = pages.indices().next();
        for i in pages.indices() {
            let item = &base.rows[i];
            if let Some(range) = &item.range
                && (i == range.start || first == Some(i))
            {
                grid = grid.boundary(i, self, 28.);
                let key = base.group_label.as_deref().unwrap_or_default();
                let prefix = if lane.is_some() {
                    String::new()
                } else {
                    format!("{key} · ")
                };
                let value = item
                    .group
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(lang.text("Без значения", "No value"));
                grid = grid.child(
                    div()
                        .flex_none()
                        .w_full()
                        .py_1()
                        .px_1()
                        .truncate()
                        .text_color(self.muted_text())
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            if item.group_icons.is_empty() && item.group_html.is_empty() {
                                div()
                                    .truncate()
                                    .child(format!("{prefix}{value} ({})", range.len()))
                            } else {
                                div()
                                    .flex()
                                    .items_center()
                                    .child(prefix)
                                    .child(
                                        self.formula_strip(
                                            value,
                                            &item.group_icons,
                                            &item.group_html,
                                            self.muted_text(),
                                            15.,
                                        )
                                        .id(("preview-group-icons", i)),
                                    )
                                    .child(format!(" ({})", range.len()))
                            },
                        ),
                );
                if let Some(values) = base.summaries.get(&range.start) {
                    grid = grid.child(summary(values));
                }
            }
            let hover = self.selected();
            let navigation = nav.clone();
            let path = item.path.clone();
            let row = div()
                .id(("preview-base-row", i))
                .flex_none()
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                })
                .when_some(item.destination(), |d, dest| {
                    d.role(Role::Button)
                        .aria_label(item.path.clone())
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .on_click(move |e, w, cx| {
                            cx.stop_propagation();
                            navigation.visit_body(dest.clone(), e.modifiers(), w, cx);
                        })
                });
            let value_cell = |column: usize, value: &str, cell: Div| {
                let icons = item
                    .icons
                    .get(&column)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let runs = item
                    .html
                    .get(&column)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let decorated = !icons.is_empty() || !runs.is_empty();
                let cell = cell
                    .id(("base-preview-cell", column))
                    .min_h(px(22.))
                    .when(column == 0 && item.available, |d| {
                        d.text_color(self.accent())
                    });
                if let Some(links) = item.links.get(&column).filter(|v| !v.is_empty()) {
                    let mut cell = cell.on_click(|_, _, cx| cx.stop_propagation());
                    for (n, link) in links.iter().enumerate() {
                        let nav = nav.clone();
                        let target = destination(link);
                        let path = format!("{}{}", link.path, link.fragment);
                        let label = if links.len() == 1 && !value.trim().is_empty() {
                            value.to_owned()
                        } else if link.label.is_empty() || link.label == path {
                            path.clone()
                        } else {
                            format!("{} · {path}", link.label)
                        };
                        cell = cell.child(
                            div()
                                .id(("preview-base-link", n))
                                .truncate()
                                .when(link.web, |d| {
                                    d.flex()
                                        .items_center()
                                        .gap_1()
                                        .child(div().flex_none().child("↗"))
                                })
                                .child(if decorated && links.len() == 1 {
                                    self.formula_strip(value, icons, runs, self.accent(), 15.)
                                        .into_any_element()
                                } else {
                                    div().truncate().child(label).into_any_element()
                                })
                                .when(target.is_some(), |d| {
                                    d.role(Role::Button)
                                        .aria_label(path.clone())
                                        .cursor_pointer()
                                        .text_color(self.accent())
                                        .hover(|d| d.underline())
                                })
                                .when(target.is_none(), |d| d.opacity(0.6))
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                                })
                                .on_click(move |e, w, cx| {
                                    cx.stop_propagation();
                                    if let Some(dest) = &target {
                                        nav.visit_body(dest.clone(), e.modifiers(), w, cx)
                                    }
                                }),
                        );
                    }
                    return if value.trim().is_empty() {
                        cell
                    } else {
                        nav.copy_button(i, column, cell, self.muted_text(), lang)
                    };
                }
                let cell = if let Some(paths) = item.images.get(&column) {
                    cell.child(base.image_strip(paths, self))
                } else if decorated {
                    cell.child(self.formula_strip(value, icons, runs, self.normal_text(), 15.))
                } else {
                    cell.child(div().truncate().child(value.to_owned()))
                };
                if value.trim().is_empty() {
                    cell
                } else {
                    let title = base
                        .headers
                        .get(column)
                        .map(String::as_str)
                        .unwrap_or_default();
                    let hint = format!("{title} · {}", value.chars().take(500).collect::<String>());
                    let cell = cell.aria_label(hint.clone()).tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    });
                    nav.copy_button(i, column, cell, self.muted_text(), lang)
                }
            };
            let row = match &base.style {
                Presentation::Table => {
                    let mut row = row
                        .flex()
                        .w_full()
                        .text_xs()
                        .border_b_1()
                        .border_color(self.chrome_line());
                    for (n, (value, width)) in item.cells.iter().zip(&base.widths).enumerate() {
                        row = row.child(value_cell(
                            n,
                            value,
                            div()
                                .w(px(*width))
                                .flex_none()
                                .pl_2()
                                .py_1()
                                .border_r_1()
                                .border_color(self.chrome_line()),
                        ));
                    }
                    row
                }
                Presentation::List {
                    marker,
                    indent,
                    separator,
                } => {
                    let prefix = match marker {
                        Marker::Bullet => "•".to_string(),
                        Marker::Number => format!("{}.", i + 1),
                        Marker::None => String::new(),
                    };
                    let mut list = div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .when(*indent, |d| d.flex_col())
                        .when(!*indent, |d| d.flex_wrap().items_center());
                    let mut first = true;
                    for (n, value) in item
                        .cells
                        .iter()
                        .enumerate()
                        .filter(|(n, v)| !v.trim().is_empty() || item.links.contains_key(n))
                    {
                        if !*indent && !first {
                            list = list.child(separator.clone());
                        }
                        let field = div()
                            .min_w_0()
                            .max_w_full()
                            .when(*indent && first, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .when(*indent && !first, |d| {
                                d.pl_3().text_xs().text_color(self.muted_text())
                            });
                        list = list.child(value_cell(n, value, field));
                        first = false;
                    }
                    if first {
                        list = list.child(div().truncate().child(item.path.clone()));
                    }
                    row.flex()
                        .items_start()
                        .py_1()
                        .px_1()
                        .gap_1()
                        .rounded_sm()
                        .when(!prefix.is_empty(), |r| {
                            r.child(
                                div()
                                    .flex_none()
                                    .text_color(self.muted_text())
                                    .child(prefix),
                            )
                        })
                        .child(list)
                }
                Presentation::Cards {
                    width,
                    aspect,
                    contain,
                } => {
                    let mut card = row
                        .w(px(*width))
                        .max_w_full()
                        .rounded_lg()
                        .overflow_hidden()
                        .border_1()
                        .border_color(self.chrome_line());
                    if let Some(cover) = &item.cover {
                        card = card.child(base.cover_frame(cover, *aspect, *contain, self));
                    }
                    let mut fields = div().p_2().flex().flex_col().gap_1();
                    for (n, (key, value)) in base.headers.iter().zip(&item.cells).enumerate() {
                        if n == 0 && value.is_empty() && !item.links.contains_key(&n) {
                            fields = fields.child(div().truncate().child(item.path.clone()));
                            continue;
                        }
                        if value.trim().is_empty() && !item.links.contains_key(&n) {
                            continue;
                        }
                        if n != 0 {
                            fields = fields.child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(self.muted_text())
                                    .child(key.clone()),
                            );
                        }
                        fields = fields.child(value_cell(
                            n,
                            value,
                            div().when(n == 0, |d| d.font_weight(FontWeight::SEMIBOLD)),
                        ));
                    }
                    card.child(fields)
                }
            };
            grid = grid.child(row);
        }
        let last = pages.index + 1 == pages.count() && base.rows.len() == base.total;
        if last {
            grid = grid.boundary(base.total, self, 28.);
        }
        let (grid, board_width) = grid.finish();
        if let Some(width) = board_width {
            body = body.w(px(width)).min_w_full().flex_none();
        }
        body = body.child(grid);
        if (base.group_label.is_none() || base.total == 0)
            && last
            && let Some(values) = base.summaries.get(&0)
        {
            body = body.child(summary(values));
        }
        body
    }
}

impl Snapshot {
    pub(super) fn horizontal(&self) -> bool {
        matches!(self.style, Presentation::Table) || self.presentation == "kanban"
    }
    pub(super) fn appearance(&self) -> serde_json::Value {
        use serde_json::json;
        match &self.style {
            Presentation::Table => json!({"widths":self.widths}),
            Presentation::Cards {
                width,
                aspect,
                contain,
            } => json!({"cardWidth":width,"aspectPercent":aspect*100.0,"contain":contain}),
            Presentation::List {
                marker,
                indent,
                separator,
            } => {
                json!({"marker":match marker {Marker::Bullet=>"bullets",Marker::Number=>"numbers",Marker::None=>"none"},"indent":indent,"separator":separator})
            }
        }
    }
}

impl Item {
    pub(super) fn cover_description(&self) -> serde_json::Value {
        use serde_json::json;
        match &self.cover {
            Some(Cover::Image(path)) => json!({"kind":"image","path":path}),
            Some(Cover::Color(c)) => json!({"kind":"color","color":format!("#{c:06x}")}),
            Some(Cover::Remote(url)) => json!({"kind":"remote","url":url}),
            Some(Cover::Unavailable) => json!({"kind":"unavailable"}),
            None => serde_json::Value::Null,
        }
    }
}

impl Content {
    pub(super) fn load_base(
        v: &Vault,
        (path, index, name): (String, usize, Option<String>),
        cancel: impl Fn() -> bool,
    ) -> vault::Result<Self> {
        let (index, doc) = v.base_selected(&path, index, name.as_deref(), &cancel)?;
        let revision = doc.file_revision().ok_or("База недоступна")?.to_owned();
        let name = doc
            .views
            .get(index)
            .ok_or("Представление отсутствует")?
            .clone();
        let mut table = doc.table?;
        let presentation = match table.presentation {
            Presentation::Table => "table",
            Presentation::Cards { .. } if table.kanban => "kanban",
            Presentation::Cards { .. } => "cards",
            Presentation::List { .. } => "list",
        };
        let total = table.rows.len();
        let mut rows = Vec::new();
        let mut bytes = table.headers.iter().map(String::len).sum::<usize>();
        let empty_lanes = EmptyLanes::capture(&table, 0, total.min(4800));
        let ranges = (0..total.min(4800))
            .map(|i| table.group_range(i))
            .collect::<Vec<_>>();
        let mut summaries = std::collections::BTreeMap::new();
        let mut omitted = false;
        if total == 0
            && let Some(values) = table.summaries.remove(&0)
        {
            if values.iter().map(String::len).sum::<usize>() <= 8192 {
                summaries.insert(0, values);
            } else {
                omitted = true;
            }
        }
        for (row, range) in table.rows.into_iter().zip(ranges) {
            if cancel() {
                return Err("Предпросмотр закрыт".into());
            }
            if let Some(Cover::Image(p) | Cover::Remote(p)) = &row.cover {
                bytes += p.len();
            }
            bytes += std::mem::size_of_val(row.group_icons.as_slice());
            bytes += std::mem::size_of_val(row.group_html.as_slice());
            bytes += row
                .html_cells
                .values()
                .map(|runs| 64 + std::mem::size_of_val(runs.as_slice()))
                .sum::<usize>();
            bytes += row
                .icon_cells
                .values()
                .map(|icons| 64 + std::mem::size_of_val(icons.as_slice()))
                .sum::<usize>();
            bytes += row
                .image_cells
                .values()
                .flatten()
                .map(|p| p.len() + 32)
                .sum::<usize>();
            bytes += row
                .link_cells
                .values()
                .flatten()
                .map(|link| link.path.len() + link.label.len() + link.fragment.len() + 96)
                .sum::<usize>();
            bytes += row.path.len()
                + row.group.as_ref().map_or(0, String::len)
                + row
                    .cells
                    .iter()
                    .map(|c| c.len() + std::mem::size_of::<String>())
                    .sum::<usize>();
            let summary = table.summaries.remove(&rows.len());
            if let Some(values) = &summary {
                bytes += values
                    .iter()
                    .map(|value| value.len() + std::mem::size_of::<String>())
                    .sum::<usize>();
            }
            if bytes > 128 * 1024 {
                break;
            }
            if let Some(values) = summary {
                summaries.insert(rows.len(), values);
            }
            let available = v.contains_note(&row.path)
                || v.is_board(&row.path)
                || v.is_base(&row.path)
                || v.local_media(&row.path).is_some();
            rows.push(Item {
                path: row.path,
                cells: row.cells,
                links: row.link_cells,
                images: row.image_cells,
                icons: row.icon_cells,
                group: row.group,
                group_icons: row.group_icons,
                group_html: row.group_html,
                html: row.html_cells,
                range,
                cover: row.cover,
                available,
            });
        }
        if cancel() || v.base_changed(&path, &revision) {
            return Err("База изменилась во время предпросмотра".into());
        }
        Ok(Self {
            path,
            text: String::new(),
            lines: Vec::new(),
            picture: None,
            media: None,
            pages: pages::Pages::base(rows.len(), omitted || rows.len() < total),
            canvas: None,
            base: Some(Snapshot {
                revision,
                index,
                name,
                presentation,
                random_sample: table.random_sample,
                style: table.presentation,
                widths: table.widths,
                group_label: table.group_label,
                empty_lanes,
                summaries,
                covers: Default::default(),
                total,
                rows,
                headers: table.headers,
                skipped: table.skipped,
                incomplete_yaml: table.incomplete_yaml,
                incomplete_backlinks: table.incomplete_backlinks,
            }),
        })
    }
}
