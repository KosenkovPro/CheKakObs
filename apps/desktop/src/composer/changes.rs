use super::*;
use std::ops::Range;
use vault::comparison::{ChangeRegion, change_regions};

pub(crate) struct Changes {
    pub(crate) file: usize,
    index: usize,
    part: usize,
    regions: Option<Vec<ChangeRegion>>,
    identity: Arc<()>,
    _job: Task<()>,
}

fn parts(r: &ChangeRegion) -> usize {
    r.before.len().max(r.after.len()).div_ceil(PART).max(1)
}

fn chunk(s: &str, range: &Range<usize>, part: usize) -> Range<usize> {
    let edge = |i: usize| {
        let mut at = (range.start + i * PART).min(range.end);
        while !s.is_char_boundary(at) {
            at -= 1
        }
        at
    };
    edge(part)..edge(part + 1)
}

impl Changes {
    pub(crate) fn turn(&mut self, forward: bool) {
        let step = |at: usize, count: usize| {
            if forward {
                (at + 1 < count).then_some(at + 1)
            } else {
                at.checked_sub(1)
            }
        };
        let Some(regions) = &self.regions else {
            return;
        };
        let Some(region) = regions.get(self.index) else {
            return;
        };
        if let Some(part) = step(self.part, parts(region)) {
            self.part = part;
        } else if let Some(index) = step(self.index, regions.len()) {
            self.index = index;
            self.part = if forward {
                0
            } else {
                parts(&regions[index]) - 1
            };
        }
    }
    pub(crate) fn show(
        slot: &mut Option<Self>,
        pair: Option<(&str, Option<&str>, Option<&str>)>,
        file: usize,
        index: usize,
        part: usize,
        lookup: fn(&mut Desk) -> Option<&mut Changes>,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        if let Some(cache) = slot.as_mut().filter(|c| c.file == file) {
            let regions = cache.regions.as_ref().ok_or("Wait for change navigation")?;
            let region = regions.get(index).ok_or("Unknown change")?;
            if part >= parts(region) {
                return Err("Unknown change page");
            }
            cache.index = index;
            cache.part = part;
            cx.notify();
            return Ok(());
        }
        if index != 0 || part != 0 {
            return Err("Start at change 0 and page 0 for this file");
        }
        let (_, a, b) = pair.ok_or("Unknown file")?;
        let (a, b) = (
            a.unwrap_or_default().to_owned(),
            b.unwrap_or_default().to_owned(),
        );
        let version = Arc::new(());
        let identity = version.clone();
        let task = cx
            .background_executor()
            .spawn(async move { change_regions(&a, &b) });
        let job = cx.spawn(async move |this, cx| {
            let regions = task.await;
            let _ = this.update(cx, |desk, cx| {
                if let Some(cache) = lookup(desk)
                    && Arc::ptr_eq(&cache.identity, &version)
                {
                    cache.regions = Some(regions);
                    cx.notify();
                }
            });
        });
        *slot = Some(Changes {
            identity,
            file,
            index,
            part,
            regions: None,
            _job: job,
        });
        cx.notify();
        Ok(())
    }

    pub(crate) fn snapshot(
        &self,
        pair: Option<(&str, Option<&str>, Option<&str>)>,
    ) -> serde_json::Value {
        use serde_json::json;
        let mut result = json!({"file":self.file,"pending":self.regions.is_none(),"change":self.index,"page":self.part});
        if let Some(regions) = &self.regions {
            result["count"] = json!(regions.len());
            if let Some(r) = regions.get(self.index)
                && let Some((_, a, b)) = pair
            {
                let side = |s: Option<&str>, range: &Range<usize>, line: usize| {
                    s.map(|s| {
                        let part = chunk(s, range, self.part);
                        json!({"line":line,"bytes":range,"partBytes":part,"text":&s[part.clone()]})
                    })
                };
                result["pages"] = json!(parts(r));
                result["before"] = json!(side(a, &r.before, r.before_line));
                result["after"] = json!(side(b, &r.after, r.after_line));
            }
        }
        result
    }
}

impl Desk {
    pub(crate) fn turn_composition_page(
        &mut self,
        forward: bool,
        file_key: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        let Some(plan) = p.review.as_ref() else {
            return;
        };
        let step = |at: usize, count: usize| {
            if forward {
                (at + 1 < count).then_some(at + 1)
            } else {
                at.checked_sub(1)
            }
        };
        if file_key {
            let current = p
                .composition_changes
                .as_ref()
                .map(|c| c.file)
                .or_else(|| p.composition_diff.map(|(i, _)| i));
            let files = plan.files().len();
            let next = match current {
                Some(i) => step(i, files),
                None if forward => (files > 0).then_some(0),
                None => files.checked_sub(1),
            };
            if let Some(i) = next {
                let _ = self.show_composition_change(i, 0, 0, cx);
            }
            return;
        }
        if let Some(cache) = &mut p.composition_changes {
            cache.turn(forward);
        } else if let Some((i, page)) = p.composition_diff {
            let Some((_, a, b)) = plan.change(i) else {
                return;
            };
            let pages = a
                .unwrap_or_default()
                .len()
                .max(b.unwrap_or_default().len())
                .div_ceil(PART)
                .max(1);
            if let Some(next) = step(page, pages) {
                p.composition_diff = Some((i, next))
            }
        } else {
            let n = plan.warnings().len() + plan.details().len() + plan.files().len();
            if let Some(next) = step(p.composition_page, n.div_ceil(LIMIT)) {
                p.composition_page = next
            }
        }
        cx.notify();
    }

    pub(super) fn show_composition_change(
        &mut self,
        file: usize,
        index: usize,
        part: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let p = self.picker.as_mut().ok_or("Composer closed")?;
        let plan = p.review.as_ref().ok_or("Review closed")?;
        Changes::show(
            &mut p.composition_changes,
            plan.change(file),
            file,
            index,
            part,
            |desk| desk.picker.as_mut()?.composition_changes.as_mut(),
            cx,
        )?;
        p.composition_page = (plan.warnings().len() + file) / LIMIT;
        p.composition_diff = None;
        Ok(())
    }

    pub(super) fn compose_changes(
        &self,
        plan: &Composition,
        p: &picker::Picker,
        changes: &Changes,
        cx: &Context<Self>,
    ) -> Div {
        let file = changes.file;
        let Some((path, before, after)) = plan.change(file) else {
            return div();
        };
        self.review_changes(
            (path, before, after),
            plan.files().len(),
            changes,
            |id, label, action| self.compose_action(id, label, p, action, cx),
        )
    }

    pub(crate) fn review_changes(
        &self,
        (path, before, after): (&str, Option<&str>, Option<&str>),
        files: usize,
        changes: &Changes,
        button: impl Fn(&'static str, String, ReviewAction) -> Stateful<Div>,
    ) -> Div {
        let lang = self.appearance.language;
        let file = changes.file;
        let mut view = div()
            .flex()
            .flex_col()
            .min_h_0()
            .gap_1()
            .child(div().truncate().child(path.to_owned()));
        let mut bar = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .text_sm()
            .child(button(
                "summary",
                lang.text("Все изменения", "All changes").into(),
                ReviewAction::Summary,
            ));

        if files > 1 {
            bar = bar.child(format!(
                "{} {} / {files}",
                lang.text("Файл", "File"),
                file + 1
            ));
            if file > 0 {
                bar = bar.child(button(
                    "file-prev",
                    lang.text("← Файл", "← File").into(),
                    ReviewAction::Open(file - 1),
                ));
            }
            if file + 1 < files {
                bar = bar.child(button(
                    "file-next",
                    lang.text("Файл →", "File →").into(),
                    ReviewAction::Open(file + 1),
                ));
            }
        }
        let region = changes
            .regions
            .as_ref()
            .and_then(|rs| rs.get(changes.index));
        {
            let full_page = region.map_or(0, |r| {
                let at = if r.before.len() > r.after.len() {
                    r.before.start
                } else {
                    r.after.start
                };
                at / PART + changes.part
            });
            bar = bar.child(button(
                "compose-full",
                lang.text("Весь файл", "Whole file").into(),
                ReviewAction::Part(file, full_page),
            ));
        }
        let Some(regions) = &changes.regions else {
            return view
                .child(bar)
                .child(lang.text("Сравнение версий…", "Comparing versions…"));
        };
        let Some(r) = region else {
            return view.child(bar).child(if before.is_none() {
                lang.text("Создание пустой заметки", "Creating an empty note")
            } else if after.is_none() {
                lang.text("Удаление пустой заметки", "Deleting an empty note")
            } else {
                lang.text("Текст совпадает", "Identical text")
            });
        };
        let index = changes.index;
        let page = changes.part;
        let pages = parts(r);
        bar = bar.child(format!(
            "{} {} / {}",
            lang.text("Правка", "Change"),
            index + 1,
            regions.len()
        ));
        if index > 0 {
            bar = bar.child(button(
                "change-prev",
                lang.text("Предыдущая", "Previous").into(),
                ReviewAction::Region(file, index - 1, 0),
            ))
        }
        if index + 1 < regions.len() {
            bar = bar.child(button(
                "change-next",
                lang.text("Следующая", "Next").into(),
                ReviewAction::Region(file, index + 1, 0),
            ))
        }
        if pages > 1 {
            bar = bar.child(format!(
                "{} {} / {pages}",
                lang.text("Часть", "Part"),
                page + 1
            ));
            if page > 0 {
                bar = bar.child(button(
                    "change-back",
                    lang.text("Назад", "Previous").into(),
                    ReviewAction::Region(file, index, page - 1),
                ))
            }
            if page + 1 < pages {
                bar = bar.child(button(
                    "change-more",
                    lang.text("Далее", "Next").into(),
                    ReviewAction::Region(file, index, page + 1),
                ))
            }
        }
        let mut columns = div().flex().gap_2().min_h_0();
        for (id, title, source, span, line, color) in [
            (
                "compose-minus",
                lang.text("− До", "− Before"),
                before,
                &r.before,
                r.before_line,
                0xe0526238,
            ),
            (
                "compose-plus",
                lang.text("+ После", "+ After"),
                after,
                &r.after,
                r.after_line,
                0x35b87d36,
            ),
        ] {
            let mut column = div()
                .id(SharedString::from(format!("{id}-{file}-{index}-{page}")))
                .flex_1()
                .min_w_0()
                .max_h(px(205.))
                .overflow_y_scroll()
                .bg(self.selected())
                .rounded_md()
                .p_2()
                .text_sm()
                .child(
                    div()
                        .text_color(self.accent())
                        .child(format!("{title} · {} {line}", lang.text("Стр.", "Line"))),
                );
            if let Some(text) = source {
                let part = chunk(text, span, page);
                if part.is_empty() && !span.is_empty() {
                    column = column.child(lang.text("Конец фрагмента", "End of fragment"));
                } else {
                    let start = text[..part.start]
                        .char_indices()
                        .rev()
                        .nth(95)
                        .map_or(0, |(i, _)| i);
                    let end = part.end
                        + text[part.end..]
                            .char_indices()
                            .nth(96)
                            .map_or(text.len() - part.end, |(i, _)| i);
                    // Avoid pushing the highlight below the viewport with many short
                    // lines. Adjacent pages of the change are not unchanged context.
                    let start = if part.start > span.start {
                        part.start
                    } else {
                        text[start..part.start]
                            .rmatch_indices('\n')
                            .nth(1)
                            .map_or(start, |(i, _)| start + i + 1)
                    };
                    let end = if part.end < span.end {
                        part.end
                    } else {
                        text[part.end..end]
                            .match_indices('\n')
                            .nth(1)
                            .map_or(end, |(i, _)| part.end + i)
                    };
                    let mut shown = String::new();
                    if start > 0 {
                        shown.push('…')
                    }
                    shown.push_str(&text[start..part.start]);
                    let mark = shown.len();
                    if part.is_empty() {
                        shown.push('│')
                    } else {
                        shown.push_str(
                            &text[part.clone()]
                                .replace('\u{feff}', "⟨BOM⟩")
                                .replace('\r', "␍")
                                .replace('\n', "↵\n"),
                        );
                    }
                    let highlight = mark..shown.len();
                    shown.push_str(&text[part.end..end]);
                    if end < text.len() {
                        shown.push('…')
                    }
                    column = column.child(StyledText::new(shown).with_highlights([(
                        highlight,
                        HighlightStyle {
                            background_color: Some(rgba(color).into()),
                            ..Default::default()
                        },
                    )]));
                }
            } else {
                column = column.child(lang.text("Файла нет", "File does not exist"))
            }
            columns = columns.child(column);
        }
        view = view.child(bar);
        view.child(columns)
    }
}
