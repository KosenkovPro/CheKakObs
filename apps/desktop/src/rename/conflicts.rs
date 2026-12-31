use super::*;

pub(super) const CONFLICT_PAGE: usize = 6;

pub(super) const ROOTS_PER_PAGE: usize = 4;

pub(super) struct Report {
    input: gpui_component::input::Rope,
    conflicts: Vec<vault::MoveConflict>,
    all: Exclusions,
    already_here: Exclusions,
}

#[derive(Default)]
pub(super) struct Exclusions {
    roots: BTreeSet<String>,
    pub count: usize,
}

impl Exclusions {
    fn add(&mut self, root: &str, count: usize) {
        if self.roots.insert(root.to_owned()) {
            self.count += count;
        }
    }

    pub fn roots(&self) -> usize {
        self.roots.len()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.roots.contains(path)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Filter {
    All,
    AlreadyHere,
}

impl Rename {
    pub(super) fn set_move_conflicts(
        &mut self,
        input: gpui_component::input::Rope,
        conflicts: Vec<vault::MoveConflict>,
    ) {
        let mut all = Exclusions::default();
        let mut already_here = Exclusions::default();
        for conflict in &conflicts {
            if let Some((root, count)) = self.exclusion(&conflict.from) {
                all.add(root, count);
                if matches!(conflict.block, vault::MoveBlock::AlreadyHere) {
                    already_here.add(root, count);
                }
            }
            // Never make the order of the source paths decide which duplicate wins.
            if let Some((root, count)) = self.duplicate_exclusion(conflict) {
                all.add(root, count);
            }
        }
        self.conflicts = Some(Report {
            input,
            conflicts,
            all,
            already_here,
        });
    }

    pub(super) fn exclusions(&self, filter: Filter, cx: &App) -> Option<&Exclusions> {
        if self.move_conflicts(cx).is_empty() {
            return None;
        }
        let report = self.conflicts.as_ref()?;
        let batch = match filter {
            Filter::All => &report.all,
            Filter::AlreadyHere => &report.already_here,
        };
        (batch.count > 0 && batch.roots.len() < self.roots.len()).then_some(batch)
    }

    pub(super) fn rebuild_roots(&mut self) {
        self.roots.clear();
        // Sorted paths keep every selected folder next to all its descendants.
        for path in self.group.iter().flatten() {
            if let Some(mut prev) = self.roots.last_entry()
                && prev.key().ends_with('/')
                && path.starts_with(prev.key())
            {
                *prev.get_mut() += 1;
            } else {
                self.roots.insert(path.clone(), 1);
            }
        }
        if let Some(page) = &mut self.selection_page {
            *page = (*page).min(self.roots.len().saturating_sub(1) / ROOTS_PER_PAGE);
        }
    }

    // Never leave children selected when excluding their selected ancestor.
    fn selection_at<'a>(
        group: &'a BTreeSet<String>,
        root: &'a str,
    ) -> impl Iterator<Item = &'a String> {
        group
            .range(root.to_owned()..)
            .take_while(move |p| p.as_str() == root || (root.ends_with('/') && p.starts_with(root)))
    }

    pub(super) fn exclusion<'a>(&self, from: &'a str) -> Option<(&'a str, usize)> {
        let group = self.group.as_ref()?;
        if !group.contains(from) {
            return None;
        }
        let root = from
            .match_indices('/')
            .map(|(i, _)| &from[..=i])
            .find(|p| group.contains(*p))
            .unwrap_or(from);
        let count = *self.roots.get(root)?;
        (count < group.len()).then_some((root, count))
    }

    pub(super) fn duplicate_exclusion<'a>(
        &self,
        conflict: &'a vault::MoveConflict,
    ) -> Option<(&'a str, usize)> {
        if let vault::MoveBlock::Duplicate { other } = &conflict.block {
            self.exclusion(other)
        } else {
            None
        }
    }

    pub(crate) fn move_conflicts(&self, cx: &App) -> &[vault::MoveConflict] {
        let Some(report) = &self.conflicts else {
            return &[];
        };
        let input = self.input.read(cx);
        if input.is_composing()
            || !ropey::extra::esoterica::ropes_are_instances(input.text(), &report.input)
        {
            return &[];
        }
        &report.conflicts
    }
}

pub(super) enum SelectionChange<'a> {
    Exclude(&'a str),
    ExcludeBatch(Filter),
    Restore(&'a str),
    RestoreAll,
}

impl Desk {
    pub(super) fn change_move_selection(
        &mut self,
        change: SelectionChange<'_>,
        cx: &mut Context<Self>,
    ) -> Result<usize, &'static str> {
        let r = self.rename.as_mut().ok_or("Rename closed")?;
        if r.plan.is_some()
            || !matches!(r.rev, Revision::Ready(_))
            || self.picker.is_some()
            || r.input.read(cx).is_composing()
        {
            return Err("Return to the move input first");
        }
        // Resolve every subtree before changing the group so a stale request is all-or-nothing.
        let roots = match &change {
            SelectionChange::ExcludeBatch(filter) => {
                let batch = r
                    .exclusions(*filter, cx)
                    .ok_or("Refresh conflicts or keep at least one move")?;
                Some(batch.roots.clone())
            }
            SelectionChange::Exclude(root) => Some(BTreeSet::from([(*root).to_owned()])),
            _ => None,
        };
        let group = r.group.as_mut().ok_or("Not a batch move")?;
        match change {
            SelectionChange::RestoreAll => {
                if r.omitted.is_empty() {
                    return Err("No excluded paths");
                }
                group.extend(std::mem::take(&mut r.omitted).into_values().flatten());
            }
            SelectionChange::Restore(root) => {
                group.extend(r.omitted.remove(root).ok_or("Unknown excluded path")?);
            }
            SelectionChange::Exclude(_) | SelectionChange::ExcludeBatch(_) => {
                let roots = roots.ok_or("Choose paths to exclude")?;
                if roots.is_empty() || roots.len() >= r.roots.len() {
                    return Err("Choose selected roots and keep at least one move");
                }
                let mut omitted = Vec::with_capacity(roots.len());
                for root in roots {
                    let expected = r.roots.get(&root).ok_or("Choose a selected root")?;
                    let removed: Vec<_> = Rename::selection_at(group, &root).cloned().collect();
                    if removed.len() != *expected || r.omitted.contains_key(&root) {
                        return Err("Selection changed. Refresh the move");
                    }
                    omitted.push((root, removed));
                }
                for (root, removed) in omitted {
                    for path in &removed {
                        group.remove(path);
                    }
                    r.omitted.insert(root, removed);
                }
            }
        }
        r.source = format!(
            "{} · {}",
            self.appearance
                .language
                .text("Выбрано объектов", "Selected items"),
            group.len()
        );
        r.review_destination = true;
        r.plan_generation += 1;
        r.review_page = 0;
        r.conflicts = None;
        r.layouts = Default::default();
        self.status = self
            .appearance
            .language
            .text(
                "Состав изменён. Проверьте перенос заново",
                "Selection changed. Review the move again",
            )
            .into();
        let count = group.len();
        r.rebuild_roots();
        cx.notify();
        Ok(count)
    }

    fn move_selection_button(
        &self,
        r: &Rename,
        root: &str,
        count: usize,
        restore: bool,
        index: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let lang = self.appearance.language;
        let action = if restore {
            lang.text("Вернуть", "Restore")
        } else {
            lang.text("Исключить", "Exclude")
        };
        let label = if count > 1 {
            format!("{action} · {count}")
        } else {
            action.to_owned()
        };
        let hint = format!("{label} · {root}");
        let path = root.to_owned();
        let id = (r.input.entity_id(), r.plan_generation);
        div()
            .id((
                if restore {
                    "restore-move"
                } else {
                    "exclude-move"
                },
                index,
            ))
            .role(Role::Button)
            .aria_label(hint.clone())
            .cursor_pointer()
            .flex_shrink_0()
            .rounded_sm()
            .px_2()
            .py_1()
            .bg(self.selected())
            .text_xs()
            .child(label)
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                w.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |s, _, _, cx| {
                cx.stop_propagation();
                if s.rename
                    .as_ref()
                    .is_some_and(|r| (r.input.entity_id(), r.plan_generation) == id)
                {
                    let action = if restore {
                        SelectionChange::Restore(&path)
                    } else {
                        SelectionChange::Exclude(&path)
                    };
                    let _ = s.change_move_selection(action, cx);
                }
            }))
    }

    pub(super) fn show_move_roots(
        &mut self,
        page: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let r = self.rename.as_mut().ok_or("Rename closed")?;
        if r.group.is_none()
            || r.plan.is_some()
            || !matches!(r.rev, Revision::Ready(_))
            || page.is_some_and(|p| p >= r.roots.len().div_ceil(ROOTS_PER_PAGE))
        {
            return Err("Refresh selected move roots");
        }
        r.selection_page = page;
        cx.notify();
        Ok(())
    }

    pub(super) fn selected_moves(&self, r: &Rename, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let pages = r.roots.len().div_ceil(ROOTS_PER_PAGE);
        let turn = |label: &'static str, target: Option<usize>| {
            let id = (r.input.entity_id(), r.plan_generation);
            div()
                .id(label)
                .role(Role::Button)
                .aria_label(label)
                .cursor_pointer()
                .rounded_sm()
                .px_2()
                .bg(self.selected())
                .child(label)
                .on_mouse_down(MouseButton::Left, |_, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |s, _, _, cx| {
                    cx.stop_propagation();
                    if s.rename
                        .as_ref()
                        .is_some_and(|r| (r.input.entity_id(), r.plan_generation) == id)
                    {
                        let _ = s.show_move_roots(target, cx);
                    }
                }))
        };
        let mut header = div().flex().gap_2().items_center().child(format!(
            "{} · {}",
            lang.text("К переносу", "Moving"),
            r.roots.len()
        ));
        let mut panel = div().text_sm();
        let Some(page) = r.selection_page else {
            return panel.child(header.child(turn(
                lang.text("Показать состав", "Show selection"),
                Some(0),
            )));
        };
        header = header.child(turn(lang.text("Свернуть список", "Hide selection"), None));
        if pages > 1 {
            header = header
                .when(page > 0, |row| {
                    row.child(turn(
                        lang.text("← Ранее", "← Previous"),
                        page.checked_sub(1),
                    ))
                })
                .child(format!("{} / {pages}", page + 1))
                .when(page + 1 < pages, |row| {
                    row.child(turn(lang.text("Дальше →", "Next →"), Some(page + 1)))
                });
        }
        panel = panel.child(header);
        for (index, (root, count)) in r
            .roots
            .iter()
            .enumerate()
            .skip(page * ROOTS_PER_PAGE)
            .take(ROOTS_PER_PAGE)
        {
            let hint = root.clone();
            panel =
                panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .py_1()
                        .child(
                            div()
                                .id(("selected-path", index))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(root.clone())
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                                }),
                        )
                        .when(r.roots.len() > 1, |row| {
                            row.child(div().id(("selected-action", index)).child(
                                self.move_selection_button(r, root, *count, false, index, cx),
                            ))
                        }),
                );
        }
        panel
    }

    pub(super) fn omitted_moves(&self, r: &Rename, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let count: usize = r.omitted.values().map(Vec::len).sum();
        let editable = r.plan.is_none() && matches!(r.rev, Revision::Ready(_));
        let mut rows = div().id("omitted-moves").max_h(px(88.)).overflow_y_scroll();
        for (index, (root, paths)) in r.omitted.iter().enumerate() {
            let hint = root.clone();
            rows = rows.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .py_1()
                    .child(
                        div()
                            .id(("omitted-path", index))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(root.clone())
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                            }),
                    )
                    .when(editable, |row| {
                        row.child(self.move_selection_button(r, root, paths.len(), true, index, cx))
                    }),
            );
        }
        div()
            .text_sm()
            .child(format!(
                "{} · {count}",
                lang.text("Останутся на месте", "Staying in place")
            ))
            .when(editable && r.omitted.len() > 1, |panel| {
                let id = (r.input.entity_id(), r.plan_generation);
                let label = lang.text("Вернуть все", "Restore all");
                panel.child(
                    div()
                        .id("restore-all-moves")
                        .role(Role::Button)
                        .aria_label(label)
                        .cursor_pointer()
                        .rounded_sm()
                        .px_2()
                        .bg(self.selected())
                        .child(label)
                        .on_mouse_down(MouseButton::Left, |_, w, cx| {
                            w.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            if s.rename
                                .as_ref()
                                .is_some_and(|r| (r.input.entity_id(), r.plan_generation) == id)
                            {
                                let _ = s.change_move_selection(SelectionChange::RestoreAll, cx);
                            }
                        })),
                )
            })
            .child(rows)
            .child(div().text_xs().child(lang.text(
                "Ссылки в этих файлах могут обновиться",
                "Links in these files may still be updated",
            )))
    }

    pub(crate) fn turn_move_conflicts(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(r) = &self.rename else { return };
        let page = if forward {
            r.review_page + 1
        } else {
            r.review_page.saturating_sub(1)
        };
        let _ = self.move_conflict_page(page, cx);
    }

    pub(crate) fn move_conflict_page(
        &mut self,
        page: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let r = self.rename.as_mut().ok_or("Rename closed")?;
        if page >= r.move_conflicts(cx).len().div_ceil(CONFLICT_PAGE) {
            return Err("Refresh move conflicts");
        }
        r.review_page = page;
        cx.notify();
        Ok(())
    }

    pub(super) fn move_conflict_panel(&self, r: &Rename, cx: &Context<Self>) -> Div {
        let conflicts = r.move_conflicts(cx);
        let lang = self.appearance.language;
        let page = r.review_page;
        let pages = conflicts.len().div_ceil(CONFLICT_PAGE);
        let alert = rgb(if self.appearance.light {
            0x924617
        } else {
            0xffcc88
        });
        let turn = |label: &'static str, target| {
            let id = (r.input.entity_id(), r.plan_generation);
            div()
                .id(label)
                .role(Role::Button)
                .aria_label(label)
                .cursor_pointer()
                .rounded_sm()
                .px_2()
                .bg(self.selected())
                .child(label)
                .on_click(cx.listener(move |s, _, _, cx| {
                    if s.rename
                        .as_ref()
                        .is_some_and(|r| (r.input.entity_id(), r.plan_generation) == id)
                    {
                        let _ = s.move_conflict_page(target, cx);
                    }
                }))
        };
        let mut panel = div().flex().flex_col().gap_1().text_sm().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_color(alert).child(format!(
                    "{} · {}",
                    lang.text("Перенос заблокирован", "Move blocked"),
                    conflicts.len()
                )))
                .when(page > 0, |row| {
                    row.child(turn(lang.text("← Назад", "← Back"), page - 1))
                })
                .when(pages > 1, |row| {
                    row.child(format!("{} / {pages}", page + 1))
                })
                .when(page + 1 < pages, |row| {
                    row.child(turn(lang.text("Далее →", "Next →"), page + 1))
                }),
        );
        let mut filters = div().flex().flex_wrap().gap_1().text_xs();
        let mut shown = false;
        for (filter, key, label, hint) in [
            (Filter::All, "exclude-conflicts",
                lang.text("Исключить все конфликты", "Exclude all conflicts"),
                lang.text("Исключить на всех страницах, включая все совпадающие имена. Файлы останутся на месте.",
                    "Exclude conflicts on every page, including both sides of duplicate names. Files stay in place.")),
            (Filter::AlreadyHere, "exclude-already-here",
                lang.text("Исключить те, что уже здесь", "Exclude items already here"),
                lang.text("Исключить только объекты, уже находящиеся в папке назначения.",
                    "Exclude only items already in the destination folder.")),
        ] {
            let Some(batch) = r.exclusions(filter, cx) else { continue };
            let id = (r.input.entity_id(), r.plan_generation);
            let title = format!("{label} · {}", batch.count);
            shown = true;
            filters = filters.child(div()
                .id(key).role(Role::Button).aria_label(title.clone()).tab_index(0)
                .focus_visible(|row| row.underline()).rounded_sm().px_2().py_1()
                .cursor_pointer().bg(self.selected()).child(title)
                .tooltip(move |w,cx|gpui_component::tooltip::Tooltip::new(hint).build(w,cx))
                .on_mouse_down(MouseButton::Left, |_,w,cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(cx.listener(move |s,_,_,cx| {
                    cx.stop_propagation();
                    if s.rename.as_ref().is_some_and(|r| (r.input.entity_id(), r.plan_generation) == id) {
                        let _ = s.change_move_selection(SelectionChange::ExcludeBatch(filter),cx);
                    }
                })));
        }
        if shown {
            panel = panel.child(filters);
        }
        for (index, c) in conflicts
            .iter()
            .enumerate()
            .skip(page * CONFLICT_PAGE)
            .take(CONFLICT_PAGE)
        {
            let alternate = r.duplicate_exclusion(c);
            let reason = if alternate.is_some() {
                lang.text(
                    "Два объекта с одним именем. Исключите один из них",
                    "Two items share a name. Exclude one",
                )
                .to_owned()
            } else {
                c.message(lang)
            };
            let path = format!("{} → {}", c.from, c.to);
            let hint = format!("{path}\n{reason}");
            panel = panel.child(
                div()
                    .id(("move-conflict", index))
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(path))
                            .child(div().truncate().text_xs().text_color(alert).child(reason)),
                    )
                    .when_some(r.exclusion(&c.from), |row, (root, count)| {
                        row.child(self.move_selection_button(r, root, count, false, index * 2, cx))
                    })
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                    }),
            );
            if let Some((other, count)) = alternate {
                let hint = other.to_owned();
                panel = panel.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .id(("move-duplicate", index))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(other.to_owned())
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                                }),
                        )
                        .child(self.move_selection_button(
                            r,
                            other,
                            count,
                            false,
                            index * 2 + 1,
                            cx,
                        )),
                );
            }
        }
        panel
    }
}
