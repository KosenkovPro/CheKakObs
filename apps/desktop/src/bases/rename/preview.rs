use super::*;
use std::collections::HashMap;
use vault::bases::Table;

const PAGE: usize = 20;

#[derive(Clone, Copy, PartialEq)]
enum List {
    Visible,
    Added,
    Removed,
    Totals,
}

pub(super) struct Preview {
    _task: Task<()>,
    ticket: Arc<()>,
    tree: std::sync::Weak<Vault>,
    result: Option<vault::Result<Report>>,
    list: List,
    offset: usize,
}
struct Report {
    formula: Option<(String, Vec<String>)>,
    sample: Option<appearance::Sample>,
    before: usize,
    visible: Vec<String>,
    groups: Vec<(usize, String)>,
    previous: Vec<Option<usize>>,
    added: Vec<usize>,
    removed: Vec<String>,
    warnings: String,
    totals: Vec<(usize, Vec<String>)>,
    headers: Vec<String>,
}
fn issues(t: &Table) -> [usize; 3] {
    [t.skipped, t.incomplete_yaml, t.incomplete_backlinks]
}
impl Report {
    fn compare(
        before: Vec<String>,
        issues_before: [usize; 3],
        table: Table,
        show_sample: bool,
        formula: Option<(String, Vec<String>)>,
    ) -> Self {
        let sample = if show_sample {
            appearance::Sample::new(&table)
        } else {
            None
        };
        let issues_after = issues(&table);
        let mut warnings = String::new();
        for (i, label) in [
            "Пропущенные файлы",
            "Неполный YAML",
            "Неполные обратные ссылки",
        ]
        .iter()
        .enumerate()
        {
            if issues_before[i] > 0 || issues_after[i] > 0 {
                warnings.push_str(&format!(
                    "{label} · {} → {}\n",
                    issues_before[i], issues_after[i]
                ));
            }
        }
        if table.empty_group_count() > 0 {
            let labels = (0..=table.rows.len())
                .flat_map(|i| table.empty_groups_before(i))
                .take(5)
                .map(|name| {
                    if name.is_empty() {
                        "Без значения"
                    } else {
                        name
                    }
                })
                .map(|name| name.chars().take(80).collect::<String>())
                .collect::<Vec<_>>();
            warnings.push_str(&format!(
                "Пустых групп · {} · {}\n",
                table.empty_group_count(),
                labels.join(" · ")
            ));
        }
        let mut groups = Vec::new();
        if table.group_label.is_some() {
            for (i, row) in table.rows.iter().enumerate() {
                if i == 0 || !table.rows[i - 1].same_group(row) {
                    groups.push((
                        i,
                        row.group
                            .as_deref()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Без значения")
                            .to_owned(),
                    ));
                }
            }
        }
        let headers = table
            .headers
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let key = table.column_key(i).unwrap_or(name);
                if name == key {
                    name.clone()
                } else {
                    format!("{name} ({key})")
                }
            })
            .collect();
        let count = before.len();
        let visible: Vec<_> = table.rows.into_iter().map(|r| r.path).collect();
        let mut left: HashMap<&str, usize> = before
            .iter()
            .enumerate()
            .map(|(i, p)| (p.as_str(), i))
            .collect();
        let previous: Vec<_> = visible.iter().map(|p| left.remove(p.as_str())).collect();
        let added = previous
            .iter()
            .enumerate()
            .filter_map(|(i, old)| old.is_none().then_some(i))
            .collect();
        let removed = before
            .iter()
            .filter(|p| left.contains_key(p.as_str()))
            .cloned()
            .collect();
        Self {
            formula,
            sample,
            totals: table.summaries.into_iter().collect(),
            headers,
            before: count,
            visible,
            groups,
            previous,
            added,
            removed,
            warnings,
        }
    }
    fn count(&self, list: List) -> usize {
        match list {
            List::Visible => self.visible.len(),
            List::Added => self.added.len(),
            List::Removed => self.removed.len(),
            List::Totals => self.totals.len(),
        }
    }
    fn path(&self, list: List, i: usize) -> &str {
        match list {
            List::Visible => &self.visible[i],
            List::Added => &self.visible[self.added[i]],
            List::Removed => &self.removed[i],
            List::Totals => unreachable!(),
        }
    }
}
impl Preview {
    pub fn ready(&self, v: &Arc<Vault>) -> bool {
        self.tree.ptr_eq(&Arc::downgrade(v)) && matches!(self.result, Some(Ok(_)))
    }
    pub fn finished(&self) -> bool {
        self.result.is_some()
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub fn start(
        v: Arc<Vault>,
        doc: &Document,
        plan: &RenamePlan,
        sort: Option<(usize, bool)>,
        show_sample: bool,
        formula_key: Option<String>,
        summary: Option<String>,
        cx: &mut Context<Desk>,
    ) -> vault::Result<Self> {
        let table = doc.table.as_ref().map_err(Clone::clone)?;
        let before = table.rows.iter().map(|r| r.path.clone()).collect();
        let previous_values = formula_key.as_ref().and_then(|key| {
            let col =
                (0..table.headers.len()).find(|&i| table.column_key(i) == Some(key.as_str()))?;
            Some(
                table
                    .rows
                    .iter()
                    .filter_map(|row| Some((row.path.clone(), row.cells.get(col)?.clone())))
                    .collect::<HashMap<_, _>>(),
            )
        });
        let issues_before = issues(table);
        let randomized_before = table.random_sample.is_some();
        let request = plan.filter_preview(doc, sort)?;
        let ticket = Arc::new(());
        let weak = Arc::downgrade(&ticket);
        let tree = Arc::downgrade(&v);
        let job = cx.background_executor().spawn(async move {
            let result = summary
                .as_deref()
                .map_or(Ok(String::new()), |name| {
                    request.check_summary_views(&v, name, || weak.strong_count() == 0)
                })
                .and_then(|other_views| {
                    let table =
                        request.evaluate_with_formula(&v, formula_key.as_deref(), || {
                            weak.strong_count() == 0
                        })?;
                    let formula = if let Some(key) = formula_key {
                        let col = (0..table.headers.len())
                            .find(|&i| table.column_key(i) == Some(key.as_str()))
                            .ok_or("Нет вычисленного столбца")?;
                        let mut values = Vec::with_capacity(table.rows.len());
                        for row in &table.rows {
                            if weak.strong_count() == 0 {
                                return Err("Отменено".into());
                            }
                            let value = row.cells.get(col).ok_or("Нет результата формулы")?;
                            let shown = |v: &str| {
                                if v.is_empty() {
                                    "∅".to_string()
                                } else {
                                    v.replace('\n', " ↵ ")
                                }
                            };
                            let line =
                                match previous_values.as_ref().and_then(|map| map.get(&row.path)) {
                                    Some(old) if old != value => {
                                        format!("{} → {}", shown(old), shown(value))
                                    }
                                    _ => shown(value),
                                };
                            values.push(line);
                        }
                        Some((key, values))
                    } else {
                        None
                    };
                    let randomized = randomized_before || table.random_sample.is_some();
                    let mut report =
                        Report::compare(before, issues_before, table, show_sample, formula);
                    if randomized {
                        report.warnings.push_str("random() · При пересчёте могут измениться значения, порядок и состав строк.\n");
                    }
                    if !other_views.is_empty() {
                        report
                            .warnings
                            .push_str("Другие представления с этой сводкой\n");
                        report.warnings.push_str(&other_views);
                    }
                    Ok(report)
                });
            (weak, result)
        });
        let task = cx.spawn(async move |this, cx| {
            let (weak, result) = job.await;
            let _ = this.update(cx, |desk, cx| {
                let Some(view) = &mut desk.base else { return };
                let Some(edit) = view.edit.as_mut() else {
                    return;
                };
                let Some(preview) = &mut edit.preview else {
                    return;
                };
                if !weak.ptr_eq(&Arc::downgrade(&preview.ticket)) {
                    return;
                }
                if let Ok(report) = &result
                    && let Some(path) = report.sample.as_ref().and_then(|s| s.image())
                {
                    let mut paths = vec![path.to_owned()];
                    paths.extend(
                        view.images
                            .iter()
                            .filter(|v| v.as_str() != path)
                            .take(31)
                            .cloned(),
                    );
                    view.images = Arc::new(paths);
                }
                if edit.summaries.is_some() && result.as_ref().is_ok_and(|r| !r.totals.is_empty()) {
                    preview.list = List::Totals;
                }
                preview.result = Some(result);
                edit.reviewed = false;
                cx.notify()
            });
        });
        Ok(Self {
            tree,
            ticket,
            _task: task,
            result: None,
            list: List::Visible,
            offset: 0,
        })
    }
}
impl Desk {
    pub(super) fn filter_report(&self, p: &Preview, cx: &Context<Self>) -> Div {
        let mut area = div().pb_2().flex().flex_col().gap_1();
        if !p.tree.ptr_eq(&Arc::downgrade(&self.v)) {
            return area
                .child("Состав хранилища изменился. Пересчитайте строки перед сохранением.");
        }
        let r = match &p.result {
            None => return area.child("Пересчитываем строки текущего представления…"),
            Some(Err(message)) => {
                return area.child(
                    div()
                        .text_color(self.accent())
                        .child(format!("Не удалось пересчитать представление · {message}")),
                );
            }
            Some(Ok(r)) => r,
        };
        if let Some(sample) = &r.sample {
            area = area.child(sample.render(self))
        }
        if let Some((key, _)) = &r.formula {
            area = area.child(format!(
                "{key} · результат по файлам · ∅ означает пустое значение"
            ));
        }
        let tint = self.selected();
        let action = |id: usize, label: String, list: List, offset: usize, active: bool| {
            let weak = Arc::downgrade(&p.ticket);
            div()
                .id(("filter-report", id))
                .role(Role::Button)
                .aria_label(label.clone())
                .rounded_md()
                .px_2()
                .py_1()
                .cursor_pointer()
                .hover(move |d| d.bg(tint))
                .when(active, |d| d.bg(tint))
                .child(label)
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(p) = s
                        .base
                        .as_mut()
                        .and_then(|v| v.edit.as_mut())
                        .and_then(|e| e.preview.as_mut())
                        && weak.ptr_eq(&Arc::downgrade(&p.ticket))
                    {
                        p.list = list;
                        p.offset = offset;
                        cx.notify()
                    }
                }))
        };
        let mut tabs = div().flex().flex_wrap().gap_1();
        for (i, (list, name)) in [
            (List::Visible, "После изменения"),
            (List::Added, "Появятся"),
            (List::Removed, "Исчезнут"),
        ]
        .into_iter()
        .enumerate()
        {
            tabs = tabs.child(action(
                i,
                format!("{name} · {}", r.count(list)),
                list,
                0,
                list == p.list,
            ));
        }
        if !r.totals.is_empty() {
            tabs = tabs.child(action(
                5,
                format!("Итоги · {}", r.totals.len()),
                List::Totals,
                0,
                p.list == List::Totals,
            ));
        }
        let n = r.count(p.list);
        let end = (p.offset + PAGE).min(n);
        area = area
            .child(format!(
                "Текущее представление · строк {} → {}",
                r.before,
                r.visible.len()
            ))
            .child("Сравнение с открытым представлением с учётом лимита. Файлы не удаляются.")
            .when(!r.warnings.is_empty(), |d| {
                d.child(div().text_color(self.accent()).child(r.warnings.clone()))
            })
            .child(tabs);
        let mut page = div().flex().gap_2().items_center();
        if p.offset > 0 {
            page = page.child(action(
                3,
                "←".into(),
                p.list,
                p.offset.saturating_sub(PAGE),
                false,
            ))
        }
        if n > 0 {
            page = page.child(format!("{}–{} из {n}", p.offset + 1, end))
        }
        if end < n {
            page = page.child(action(4, "→".into(), p.list, end, false))
        }
        if n == 0 {
            return area.child("Нет строк");
        }
        if p.list == List::Totals {
            area = area.child(page);
            for (i, (start, cells)) in r.totals.iter().enumerate().take(end).skip(p.offset) {
                let group = r
                    .groups
                    .get(i)
                    .map_or("Вся таблица", |(_, label)| label.as_str());
                let count = r.totals.get(i + 1).map_or(r.visible.len(), |(pos, _)| *pos) - *start;
                let mut lines = vec![format!("{group} · строк {count}")];
                for (col, value) in cells.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
                    lines.push(format!(
                        "  {} · {}",
                        r.headers[col],
                        summaries::label(value)
                    ));
                }
                area = area.child(div().pb_2().child(lines.join("\n")));
            }
            return area;
        }
        let paths = (p.offset..end)
            .map(|i| {
                let path = r.path(p.list, i);
                if p.list != List::Visible {
                    return path.to_owned();
                }
                let mut row = match r.previous[i] {
                    Some(old) if old != i => format!("{} → {}   {path}", old + 1, i + 1),
                    Some(_) => format!("{}   {path}", i + 1),
                    None => format!("+ {}   {path}", i + 1),
                };
                if let Some((_, values)) = &r.formula {
                    row.push_str("\n    ");
                    row.push_str(&values[i]);
                }
                if !r.groups.is_empty() {
                    let g = r.groups.partition_point(|(start, _)| *start <= i) - 1;
                    let (first, label) = &r.groups[g];
                    if *first == i || p.offset == i {
                        let count =
                            r.groups.get(g + 1).map_or(r.visible.len(), |(n, _)| *n) - *first;
                        return format!("▾ {label} · {count}\n{row}");
                    }
                }
                row
            })
            .collect::<Vec<_>>()
            .join("\n");
        area.child(page).child(div().child(paths))
    }
}
