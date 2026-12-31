use super::*;

pub(super) const PAGE: usize = 12;

pub(super) fn overlaps(plan: &CardPlan, start: usize) -> (usize, Option<usize>) {
    let mut count = 0;
    let mut first = None;
    let mut next = None;
    for (i, impact) in plan.file_impacts().iter().enumerate() {
        if !impact.has_overlap() {
            continue;
        }
        count += 1;
        let page = i / PAGE * PAGE;
        if page < start {
            first.get_or_insert(page);
        }
        if page > start {
            next.get_or_insert(page);
        }
    }
    (count, next.or(first))
}

pub(super) struct Layout {
    origin: Geometry,
    step: i32,
    pub(super) moves: Vec<Shift>,
}

#[derive(Clone, Copy)]
pub(super) struct Shift {
    pub(super) key: &'static str,
    pub(super) dx: i32,
    pub(super) dy: i32,
}

impl Layout {
    pub(super) fn new(draft: &Draft, spacing: i32) -> Option<Self> {
        let Draft::Object(d) = draft else { return None };
        Some(Self {
            origin: d.file_origin()?,
            step: spacing.max(1),
            moves: vec![],
        })
    }

    pub(super) fn refresh(&mut self, draft: &Draft, plan: &CardPlan) {
        self.moves.clear();
        let Draft::Object(d) = draft else { return };
        let Some(g) = d.file_origin() else { return };
        let fits = |dx: i32, dy: i32| {
            plan.file_placements().iter().all(|(_, r)| {
                (i64::from(r.x) + i64::from(dx)).abs() <= 8_000_000
                    && (i64::from(r.y) + i64::from(dy)).abs() <= 8_000_000
            })
        };
        let s = self.step;
        for (key, dx, dy) in [
            ("left", -s, 0),
            ("up", 0, -s),
            ("down", 0, s),
            ("right", s, 0),
        ] {
            if fits(dx, dy) {
                self.moves.push(Shift { key, dx, dy });
            }
        }
        if plan
            .file_impacts()
            .iter()
            .any(|impact| impact.has_overlap())
            && let Some((dx, dy)) = d.clear_file_shift(s)
        {
            self.moves.push(Shift {
                key: "clear",
                dx,
                dy,
            });
        }
        if g != self.origin && fits(self.origin.x - g.x, self.origin.y - g.y) {
            self.moves.push(Shift {
                key: "reset",
                dx: self.origin.x - g.x,
                dy: self.origin.y - g.y,
            });
        }
    }
}

impl Edit {
    pub(super) fn placement_moves(&self) -> &[Shift] {
        self.layout.as_ref().map_or(&[], |l| l.moves.as_slice())
    }

    pub(super) fn file_batch(&self) -> bool {
        matches!(self.draft.as_ref(), Draft::Object(d) if d.files())
    }

    pub(super) fn placement_report(
        &self,
        a: &serde_json::Value,
        state: &serde_json::Value,
    ) -> chekakobs_mcp::Reply {
        use serde_json::json;
        let plan = self
            .plan
            .as_ref()
            .filter(|_| self.file_batch() && !self.pending)
            .ok_or("Wait for a file placement preview")?;
        let start = self.placement_start;
        let end = (start + PAGE).min(plan.file_placements().len());
        let offset = a["offset"].as_u64().map_or(start, |n| n as usize);
        if !(start..end).contains(&offset)
            || plan.selection_targets().len() != plan.file_placements().len()
        {
            return Err("Choose an offset on the visible placement page");
        }
        let mut lines = plan.token().lines().skip(offset);
        let rows = (offset..end).map(|i| {
            let mut item = crate::board::target_detail(plan, i, &plan.selection_targets()[i]);
            if self.placement_json {
                item["jsonLine"] = json!(lines.next());
            }
            item
        });
        let (items, next) = crate::mcp_session::record_page(a, offset, end, rows)?;
        Ok(
            json!({"path":a["path"],"revision":a["revision"],"token":state["token"],
            "draftField":"placements","placements":state["placements"],"items":items,"nextOffset":next}),
        )
    }

    pub(super) fn placement_action(
        &self,
        op: &str,
        a: &serde_json::Value,
    ) -> Result<Action, &'static str> {
        crate::mcp_session::check_parameters(
            a,
            match op {
                "cancel" => &["discard"],
                "placementPage" => &["index"],
                "shiftFiles" => &["direction"],
                "reflowFiles" => &["columns"],
                _ => &[],
            },
        )?;
        if op == "cancel" && a["discard"] == true {
            return Ok(Action::Cancel);
        }
        let plan = self
            .plan
            .as_ref()
            .ok_or("No placement preview. To cancel, supply discard=true")?;
        let total = plan.file_placements().len();
        let start = match op {
            "reflowFiles" => {
                let (min, max, _) = plan.file_column_options().ok_or("No file grid")?;
                let columns = a["columns"]
                    .as_u64()
                    .filter(|n| (min as u64..=max as u64).contains(n))
                    .ok_or("Choose columns within placements.minColumns and maxColumns")?
                    as usize;
                if columns == plan.file_columns() {
                    return Err("Grid already uses this column count");
                }
                return Ok(Action::ReflowFiles(columns));
            }
            "shiftFiles" => {
                return self
                    .placement_moves()
                    .iter()
                    .find(|m| a["direction"] == m.key)
                    .copied()
                    .map(Action::ShiftFiles)
                    .ok_or("Choose a direction in placements.moves");
            }
            "nextPage" => self.placement_start + PAGE,
            "previousPage" => self
                .placement_start
                .checked_sub(PAGE)
                .ok_or("Already on the first page")?,
            "placementPage" => {
                let i = a["index"]
                    .as_u64()
                    .filter(|&i| i < total as u64)
                    .ok_or("Supply a valid zero-based file index")?;
                (i as usize / PAGE) * PAGE
            }
            "nextOverlap" => overlaps(plan, self.placement_start)
                .1
                .ok_or("No other page with overlaps")?,
            "toggleJson" => return Ok(Action::PlacementJson),
            _ => {
                return Err(
                    "Use placementPage, nextPage, previousPage, nextOverlap, shiftFiles, reflowFiles, toggleJson or cancel with discard=true",
                );
            }
        };
        if start >= total {
            return Err("Placement outside the list");
        }
        Ok(Action::PlacementPage(start))
    }
}

impl Desk {
    pub(super) fn placement_list(&self, plan: &CardPlan, start: usize, raw: bool) -> Div {
        let entries = plan.file_placements();
        let mut list = div().flex().flex_col().gap_1().py_2();
        if raw {
            // Generated JSON strings escape newlines. The batch serializer
            // separates complete node objects with a comma and a newline.
            for line in plan.token().lines().skip(start).take(PAGE) {
                list = list.child(div().child(line.to_owned()));
            }
            return list;
        }
        let lang = self.appearance.language;
        let columns = plan.file_columns();
        for (i, (file, g)) in entries.iter().enumerate().skip(start).take(PAGE) {
            let impact = &plan.file_impacts()[i];
            let position = format!(
                "{} {} · {} {}    x {}  y {}    {} × {}",
                lang.text("Ряд", "Row"),
                i / columns + 1,
                lang.text("Столбец", "Column"),
                i % columns + 1,
                g.x,
                g.y,
                g.width,
                g.height
            );
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .p_2()
                    .bg(self.selected())
                    .child(
                        div()
                            .text_sm()
                            .text_color(self.accent())
                            .child(format!("{}", i + 1)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(file.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(self.muted_text())
                                    .child(position),
                            )
                            .when(impact.has_overlap(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .gap_1()
                                        .items_center()
                                        .child(self.tab_warning())
                                        .child(div().text_xs().child(format!(
                                            "{} {} · {} {}",
                                            lang.text("Перекрыто карточек", "Cards overlapped"),
                                            impact.overlapping_cards,
                                            lang.text(
                                                "Пересечено границ групп",
                                                "Group boundaries crossed"
                                            ),
                                            impact.crossed_groups
                                        ))),
                                )
                            })
                            .when(impact.containing_groups > 0, |d| {
                                d.child(div().text_xs().child(format!(
                                    "{} {}",
                                    lang.text("Внутри групп", "Inside groups"),
                                    impact.containing_groups
                                )))
                            }),
                    ),
            );
        }
        list
    }
}

impl Desk {
    pub(super) fn placement_map(&self, draft: &ObjectDraft, plan: &CardPlan, start: usize) -> Div {
        let lang = self.appearance.language;
        let accent = self.accent();
        let muted = self.muted_text();
        let warning = rgb(if self.appearance.light {
            0xa54200
        } else {
            0xffbd66
        });
        let page: Vec<_> = plan
            .file_placements()
            .iter()
            .zip(plan.file_impacts())
            .skip(start)
            .take(PAGE)
            .map(|((_, g), impact)| {
                (
                    *g,
                    if impact.has_overlap() {
                        warning
                    } else {
                        accent
                    },
                )
            })
            .collect();
        let Some(&(first, _)) = page.first() else {
            return div();
        };
        let mut left = first.x;
        let mut top = first.y;
        let mut right = i64::from(left);
        let mut bottom = i64::from(top);
        for (g, _) in &page {
            left = left.min(g.x);
            top = top.min(g.y);
            right = right.max(i64::from(g.x) + i64::from(g.width));
            bottom = bottom.max(i64::from(g.y) + i64::from(g.height));
        }
        let width = (right - i64::from(left)).max(1) as f32;
        let height = (bottom - i64::from(top)).max(1) as f32;
        let neighbors = draft.file_neighbors().collect::<Vec<_>>();
        let map = canvas(
            |_, _, _| (),
            move |area, _, w, _| {
                let aw = f32::from(area.size.width);
                let ah = f32::from(area.size.height);
                if aw < 1. || ah < 1. {
                    return;
                }
                let scale = (aw / width).min(ah / height) * 0.78;
                let dx = (aw - width * scale) * 0.5;
                let dy = (ah - height * scale) * 0.5;
                let mut draw = |g: Geometry, color: Rgba, group: bool, new: bool| {
                    let x = dx + (i64::from(g.x) - i64::from(left)) as f32 * scale;
                    let y = dy + (i64::from(g.y) - i64::from(top)) as f32 * scale;
                    let x2 = x + (g.width as f32 * scale).max(1.);
                    let y2 = y + (g.height as f32 * scale).max(1.);
                    if x >= aw || x2 <= 0. || y >= ah || y2 <= 0. {
                        return;
                    }
                    let mut rect = |x: f32, y: f32, x2: f32, y2: f32, alpha: f32| {
                        let x = x.max(0.);
                        let y = y.max(0.);
                        let width = x2.min(aw) - x;
                        let height = y2.min(ah) - y;
                        if width > 0. && height > 0. {
                            let bounds = Bounds::new(
                                area.origin + point(px(x), px(y)),
                                size(px(width), px(height)),
                            );
                            w.paint_quad(fill(bounds, Rgba { a: alpha, ..color }));
                        }
                    };
                    if !group {
                        rect(x, y, x2, y2, if new { 0.52 } else { 0.24 });
                    }
                    if group || new {
                        let a = if group { 0.65 } else { 1. };
                        rect(x, y, x2, y + 1., a);
                        rect(x, y2 - 1., x2, y2, a);
                        rect(x, y, x + 1., y2, a);
                        rect(x2 - 1., y, x2, y2, a);
                    }
                };
                for &(g, group) in &neighbors {
                    draw(g, muted, group, false);
                }
                for &(g, color) in &page {
                    draw(g, color, false, true);
                }
            },
        )
        .w_full()
        .h(px(124.))
        .flex_none();
        let affected = plan
            .file_impacts()
            .iter()
            .filter(|v| v.has_overlap())
            .count();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .py_2()
            .child(div().rounded_md().bg(self.selected()).child(map))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .text_color(muted)
                            .child(lang.text("На холсте", "Existing")),
                    )
                    .child(
                        div()
                            .text_color(accent)
                            .child(lang.text("Новые на странице", "New on this page")),
                    )
                    .child(div().text_color(warning).child(format!(
                        "{} {} / {}",
                        lang.text("С наложениями во всей группе", "Overlaps in batch"),
                        affected,
                        plan.file_placements().len()
                    ))),
            )
    }
}
