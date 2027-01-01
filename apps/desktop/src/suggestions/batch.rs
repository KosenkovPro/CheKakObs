use super::*;
use vault::{LinkFormat, mentions::Mention};

const STALE: &str = "Обновите список упоминаний и проверьте группу заново";

pub(super) struct Batch {
    pub(super) filter_focused: bool,
    pub(super) index: usize,
    pub(super) indices: Vec<usize>,
    pub(super) cursor: usize,
    pub(super) included: Vec<bool>,
    pub(super) format: LinkFormat,
    markup: [Option<String>; 2],
}

impl BatchChoice {
    fn include(self, current: bool, table: bool) -> bool {
        match self {
            Self::TablesOnly => table,
            Self::OutsideOnly => !table,
            Self::Invert => !current,
        }
    }
}

impl Batch {
    pub(super) fn table_counts(&self, hits: &Suggestions) -> (usize, usize) {
        self.indices
            .iter()
            .zip(&self.included)
            .filter(|(i, _)| hits.items[**i].1.in_table())
            .fold((0, 0), |(total, selected), (_, &included)| {
                (total + 1, selected + usize::from(included))
            })
    }

    pub(super) fn page(&self) -> usize {
        self.cursor / PAGE
    }

    pub(super) fn visible(&self) -> std::ops::Range<usize> {
        let start = self.page() * PAGE;
        start..(start + PAGE).min(self.indices.len())
    }

    pub(super) fn selected(&self) -> usize {
        self.included.iter().filter(|&&include| include).count()
    }

    pub(super) fn step(&self, direction: &str) -> Option<usize> {
        let last = self.indices.len() - 1;
        Some(match direction {
            "first" => 0,
            "last" => last,
            "up" | "left" => self.cursor.saturating_sub(1),
            "down" | "right" => (self.cursor + 1).min(last),
            "pageUp" => self.cursor.saturating_sub(PAGE),
            "pageDown" => (self.cursor + PAGE).min(last),
            _ => return None,
        })
    }

    pub(super) fn pages(&self) -> usize {
        self.indices.len().div_ceil(PAGE)
    }

    pub(super) fn replacement(&self, hit: &Mention) -> &str {
        self.markup[hit.in_table() as usize]
            .as_deref()
            .expect("reviewed spelling")
    }
}

impl Panel {
    pub(crate) fn batch_action(
        &mut self,
        op: Op,
        vault: &Vault,
        format: LinkFormat,
    ) -> vault::Result<()> {
        match op {
            Op::Preview(index, stamp) if self.batch.is_none() => {
                self.pick(index, &stamp).ok_or(STALE)?;
                let hits = self
                    .result
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .ok_or(STALE)?;
                let indices = hits.repeated(index).ok_or(STALE)?;
                let mut markup = [None, None];
                for &i in &indices {
                    let hit = &hits.items[i].1;
                    let slot = &mut markup[hit.in_table() as usize];
                    if slot.is_none() {
                        *slot = Some(vault.mention_markup(hit, format)?);
                    }
                }
                self.batch = Some(Batch {
                    filter_focused: false,
                    index,
                    included: vec![true; indices.len()],
                    indices,
                    cursor: 0,
                    format,
                    markup,
                });
            }
            Op::FocusBatch(index, stamp) if Arc::ptr_eq(&stamp, &self.stamp) => {
                let b = self.batch.as_mut().ok_or(STALE)?;
                if index >= b.indices.len() {
                    return Err(STALE.into());
                }
                b.cursor = index;
            }
            Op::IncludeBatch(range, enabled, stamp) if Arc::ptr_eq(&stamp, &self.stamp) => {
                let b = self.batch.as_mut().ok_or(STALE)?;
                if range.is_empty() || range.end > b.indices.len() {
                    return Err(STALE.into());
                }
                if range.len() == 1 {
                    b.cursor = range.start;
                }
                b.included[range].fill(enabled);
            }
            Op::ChooseBatch(choice, stamp) if Arc::ptr_eq(&stamp, &self.stamp) => {
                let hits = self
                    .result
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .ok_or(STALE)?;
                let b = self.batch.as_mut().ok_or(STALE)?;
                // Replace marks only. Keep the reviewed order and cursor so the
                // user can compare the same excerpt before and after the change.
                for (&index, included) in b.indices.iter().zip(&mut b.included) {
                    *included = choice.include(*included, hits.items[index].1.in_table());
                }
            }
            Op::Review(page, stamp) if Arc::ptr_eq(&stamp, &self.stamp) => {
                let b = self.batch.as_mut().ok_or(STALE)?;
                if let Some(page) = page {
                    if page >= b.pages() {
                        return Err(STALE.into());
                    }
                    b.cursor = page * PAGE;
                } else {
                    self.batch = None;
                }
            }
            _ => return Err(STALE.into()),
        }
        if let Some(b) = &mut self.batch {
            b.filter_focused = false;
        }
        self.stamp = Arc::new(());
        self.reveal.set(true);
        Ok(())
    }

    pub(crate) fn for_save(
        &self,
        index: usize,
        stamp: &Arc<()>,
        batch: bool,
        format: LinkFormat,
    ) -> vault::Result<(String, Vec<Mention>)> {
        let (target, hit) = self.pick(index, stamp).ok_or(STALE)?;
        match (&self.batch, batch) {
            (None, false) => Ok((target, vec![hit])),
            (Some(b), true) if b.index == index && b.format == format && b.selected() > 0 => {
                let hits = self
                    .result
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .ok_or(STALE)?;
                Ok((
                    target,
                    b.indices
                        .iter()
                        .zip(&b.included)
                        .filter(|&(_, &included)| included)
                        .map(|(&i, _)| hits.items[i].1.clone())
                        .collect(),
                ))
            }
            _ => Err(STALE.into()),
        }
    }
}

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep layout inputs separate from the state of the rendered view"
    )]
    pub(super) fn render_suggestion_batch(
        &self,
        mut view: Div,
        panel: &Panel,
        batch: &Batch,
        hits: &Suggestions,
        writable: bool,
        button: &impl Fn(usize, &str, Op) -> AnyElement,
        reveal: Option<&ScrollHandle>,
    ) -> Div {
        let l = self.appearance.language;
        let target = &hits.items[batch.index].0;
        view = view
            .child(div().px_2().child(format!("{} → {target}", panel.path)))
            .child(div().px_2().text_color(self.muted_text()).child(l.text(
                "Только точные совпадения без пересечений и других целей",
                "Exact matches without overlaps or alternative targets only",
            )));
        view = view.child(
            div()
                .px_2()
                .whitespace_normal()
                .text_color(self.muted_text())
                .child(crate::hotkeys::display_chord(if batch.filter_focused {
                    l.text(
                        "Tab из фильтра · Вернуться к выбору строк",
                        "Tab from filter · Return to row selection",
                    )
                } else {
                    l.text(
                        "Enter · Отметить строку   Shift+Enter · Всю страницу   Esc · Отмена",
                        "Enter · Toggle row   Shift+Enter · Toggle page   Esc · Cancel",
                    )
                })),
        );
        let count = batch.selected();
        let total = batch.indices.len();
        let visible = batch.visible();
        let all_page = batch.included[visible.clone()].iter().all(|&v| v);
        let mut controls = div().flex().flex_wrap().gap_1().child(button(
            91,
            if count == total {
                l.text("Снять все", "Clear all")
            } else {
                l.text("Выбрать все", "Select all")
            },
            Op::IncludeBatch(0..total, count != total, panel.stamp()),
        ));
        controls = controls.child(button(
            90,
            l.text("Инвертировать выбор", "Invert selection"),
            Op::ChooseBatch(BatchChoice::Invert, panel.stamp()),
        ));
        let (tables, selected_tables) = batch.table_counts(hits);
        if tables > 0 && tables < total {
            controls = controls
                .child(button(
                    93,
                    &format!(
                        "{} · {selected_tables}/{tables}",
                        l.text("Только в таблицах", "Tables only")
                    ),
                    Op::ChooseBatch(BatchChoice::TablesOnly, panel.stamp()),
                ))
                .child(button(
                    94,
                    &format!(
                        "{} · {}/{}",
                        l.text("Только вне таблиц", "Outside tables only"),
                        count - selected_tables,
                        total - tables
                    ),
                    Op::ChooseBatch(BatchChoice::OutsideOnly, panel.stamp()),
                ));
        }
        if batch.pages() > 1 {
            controls = controls.child(button(
                92,
                if all_page {
                    l.text("Снять на странице", "Clear page")
                } else {
                    l.text("Выбрать страницу", "Select page")
                },
                Op::IncludeBatch(visible.clone(), !all_page, panel.stamp()),
            ));
        }
        view = view
            .child(div().px_2().child(format!(
                "{} · {count} / {total}",
                l.text("Выбрано", "Selected")
            )))
            .child(controls)
            .child(div().px_2().text_color(self.muted_text()).child(l.text(
                "↑↓ Выбор строки   Enter · Отметить   Esc · Назад",
                "↑↓ Move   Enter · Toggle   Esc · Back",
            )));
        for pos in visible {
            let hit = &hits.items[batch.indices[pos]].1;
            let included = batch.included[pos];
            let label = if included {
                l.text("✓ Включено", "✓ Included")
            } else {
                l.text("Исключено", "Excluded")
            };
            let mut excerpt = hit.navigation();
            if hit.clipped() {
                excerpt.matched.push('…');
            }
            let mut row = div()
                .px_2()
                .py_1()
                .rounded_sm()
                .when(pos == batch.cursor, |d| {
                    d.bg(self.selected())
                        .border_l_2()
                        .border_color(self.accent())
                })
                .child(button(
                    50 + pos % PAGE,
                    &format!(
                        "{} · {} / {} · {} {}{}",
                        label,
                        pos + 1,
                        total,
                        l.text("стр.", "line"),
                        hit.row + 1,
                        if hit.in_table() {
                            l.text(" · таблица", " · table")
                        } else {
                            ""
                        }
                    ),
                    Op::IncludeBatch(pos..pos + 1, !included, panel.stamp()),
                ))
                .child(
                    div()
                        .whitespace_normal()
                        .when(!included, |d| d.text_color(self.muted_text()))
                        .child(self.link_excerpt(&excerpt)),
                );
            if included {
                row = row.child(
                    div()
                        .text_color(self.accent())
                        .whitespace_normal()
                        .child(batch.replacement(hit).to_owned()),
                );
            }
            if pos == batch.cursor
                && let Some(scroll) = reveal
            {
                row = outline::reveal_row(row, scroll);
            }
            view = view.child(row);
        }
        let mut nav = div().flex().flex_wrap().gap_1();
        if batch.page() > 0 {
            nav = nav.child(button(
                95,
                "←",
                Op::Review(Some(batch.page() - 1), panel.stamp()),
            ));
        }
        nav = nav.child(format!("{} / {}", batch.page() + 1, batch.pages()));
        if batch.page() + 1 < batch.pages() {
            nav = nav.child(button(
                96,
                "→",
                Op::Review(Some(batch.page() + 1), panel.stamp()),
            ));
        }
        view = view.child(nav).child(button(
            97,
            l.text("Отмена", "Cancel"),
            Op::Review(None, panel.stamp()),
        ));
        if count == 0 {
            view = view.child(l.text(
                "Выберите хотя бы одно упоминание",
                "Select at least one mention",
            ));
        } else if writable && self.workspace.links == batch.format {
            view = view.child(button(
                98,
                &format!(
                    "{} · {} · {}",
                    l.text("Связать и сохранить", "Link and save"),
                    count,
                    crate::hotkeys::display_chord(crate::hotkeys::SAVE_MENTIONS)
                ),
                Op::Link(batch.index, panel.stamp(), true),
            ));
        } else {
            view = view.child(l.text("Обновите упоминания", "Refresh mentions"));
        }
        view
    }
}

#[cfg(test)]
mod tests {
    use super::{BatchChoice, PAGE};

    #[test]
    fn context_replaces_manual_marks_and_inversion_spans_pages() {
        let table = |i: usize| i == 0 || i == PAGE || i == PAGE + 1;
        let mut marks = [false; PAGE + 3];
        marks[2] = true;
        for (choice, expected_table) in [
            (BatchChoice::TablesOnly, true),
            (BatchChoice::OutsideOnly, false),
            (BatchChoice::Invert, true),
            (BatchChoice::Invert, false),
        ] {
            for (i, mark) in marks.iter_mut().enumerate() {
                *mark = choice.include(*mark, table(i));
                assert_eq!(*mark, table(i) == expected_table);
            }
        }
    }
}
