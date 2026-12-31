use super::*;
use vault::bases::BaseSnapshot;

#[derive(Default)]
pub(super) struct Panel {
    entries: Vec<BaseSnapshot>,
    impact: Option<String>,
    visible: Vec<usize>,
    labels: Vec<String>,
    scroll: UniformListScrollHandle,
}

impl Panel {
    pub(super) fn filter(&mut self, query: &str) {
        let q = query.trim().to_ascii_lowercase();
        self.visible = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                (self.labels[i].to_ascii_lowercase().contains(&q) || s.id().contains(&q))
                    .then_some(i)
            })
            .collect();
        self.scroll = Default::default();
    }
}

enum Loaded {
    List(Vec<BaseSnapshot>, Vec<String>),
    Restore(Box<RenamePlan>, String),
}

impl Desk {
    pub(super) fn load_base_history(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let lang = self.appearance.language;
        let Some(view) = self.base.as_mut() else {
            return;
        };
        let Some(edit) = &mut view.edit else { return };
        let Some(panel) = &edit.history else { return };
        if edit.loading || edit.plan.is_some() || view.external.is_some() {
            return;
        }
        let Some(rev) = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.file_revision())
            .map(str::to_owned)
        else {
            return;
        };
        let item = if let Some(i) = index {
            let Some(s) = panel.entries.get(i) else {
                return;
            };
            Some(s.clone())
        } else {
            None
        };
        let path = view.path.clone();
        let v = self.v.clone();
        edit.stage = Arc::new(());
        let token = Arc::downgrade(&edit.stage);
        let cancel = token.clone();
        edit.loading = true;
        edit.error = None;
        edit.reviewed = false;
        let task = cx.background_executor().spawn(async move {
            if let Some(s) = item {
                v.plan_base_restore(&path, &rev, &s).and_then(|plan| {
                    let report = plan
                        .link_check()
                        .ok_or(lang.text("Нет плана проверки ссылок", "Missing link review plan"))?
                        .scan(&v, || cancel.strong_count() == 0)?;
                    Ok(Loaded::Restore(Box::new(plan), report.summary_in(lang)))
                })
            } else {
                v.base_history(&path, &rev, || cancel.strong_count() == 0)
                    .map(|items| {
                        let labels = items.iter().map(BaseSnapshot::label).collect();
                        Loaded::List(items, labels)
                    })
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(edit) = s
                    .base
                    .as_mut()
                    .and_then(|v| v.edit.as_mut())
                    .filter(|e| token.ptr_eq(&Arc::downgrade(&e.stage)))
                else {
                    return;
                };
                edit.loading = false;
                match result {
                    Ok(Loaded::List(items, labels)) => {
                        if let Some(h) = &mut edit.history {
                            h.entries = items;
                            h.labels = labels;
                            h.filter(&edit.input.read(cx).value());
                        }
                    }
                    Ok(Loaded::Restore(plan, impact)) => {
                        if let Some(h) = &mut edit.history {
                            h.impact = Some(impact);
                        }
                        edit.submitted = Some(edit.signature(cx));
                        edit.plan = Some(*plan);
                    }
                    Err(e) => edit.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn base_history_form(
        &self,
        mut area: Div,
        view: &View,
        edit: &Edit,
        panel: &Panel,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let button = |step| self.rename_button(view, step, cx);
        area = area.child(div().truncate().child(format!(
            "{} · {}",
            lang.text("История базы", "Base history"),
            view.path
        )));
        let mut actions = div().flex().flex_wrap().gap_1().child(button(Step::Cancel));
        if view.external.is_some() {
            area = area.child(lang.text(
                "База изменилась. Перечитайте файл.",
                "The base changed. Reload the file.",
            ));
        }
        if let Some(error) = &edit.error {
            area = area.child(error.clone());
        }
        if edit.loading {
            return area
                .child(if panel.entries.is_empty() {
                    lang.text("Чтение истории…", "Loading history…")
                } else {
                    lang.text(
                        "Проверка снимка и ссылок в заметках и на холстах…",
                        "Checking the snapshot and links in notes and canvases…",
                    )
                })
                .child(actions);
        }
        if let Some(plan) = &edit.plan {
            area=area.child(format!("{} → {}",plan.before(),plan.after()))
                .child(lang.text("Будет заменён весь файл базы. Текущая версия останется в истории. Заметки не изменятся. Ссылки на прежние представления могут перестать работать.", "This will replace the entire base file. The current version will remain in history. Notes will stay unchanged. Links to previous views may stop working."));
            let mut source = div()
                .id("base-restore-source")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .text_sm();
            if let Some(impact) = &panel.impact {
                source = source.child(div().pb_2().child(impact.clone()));
            }
            if !plan.fields().is_empty() {
                source = source.child(div().text_color(self.accent()).child(format!(
                    "{} · {}",
                    lang.text("Дополнительные поля", "Extra fields"),
                    plan.fields().join(", ")
                )));
            }
            for (label, text) in [
                (
                    lang.text("Сейчас", "Current"),
                    plan.restored_source().unwrap_or_default(),
                ),
                (
                    lang.text("После восстановления", "After restore"),
                    plan.preview(),
                ),
            ] {
                source = source
                    .child(div().py_2().text_color(self.accent()).child(label))
                    .child(div().child(text.to_owned()));
            }
            area = area.child(source);
            actions = actions.child(button(Step::Back));
            if view.external.is_none() {
                area = area.child(button(Step::Review));
                if edit.reviewed {
                    actions = actions.child(button(Step::Save));
                }
            }
        } else if panel.entries.is_empty() {
            if edit.error.is_none() {
                area = area.child(lang.text("Других версий нет", "No other versions"));
            }
        } else {
            let stage = Arc::downgrade(&edit.stage);
            area = area
                .child(Input::new(&edit.input))
                .child(format!(
                    "{} · {} {} {}",
                    lang.text("Версий", "Versions"),
                    panel.visible.len(),
                    lang.text("из", "of"),
                    panel.entries.len()
                ))
                .child(
                    uniform_list(
                        "base-history",
                        panel.visible.len(),
                        cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                            let Some(panel) = s
                                .base
                                .as_ref()
                                .and_then(|v| v.edit.as_ref())
                                .and_then(|e| e.history.as_ref())
                            else {
                                return Vec::new();
                            };
                            range
                                .filter_map(|i| {
                                    let i = *panel.visible.get(i)?;
                                    let label = panel.labels.get(i)?.clone();
                                    let stage = stage.clone();
                                    let hover = s.selected();
                                    Some(
                                        div()
                                            .id(("base-version", i))
                                            .px_2()
                                            .py_2()
                                            .truncate()
                                            .cursor_pointer()
                                            .hover(move |d| d.bg(hover))
                                            .child(label)
                                            .on_click(cx.listener(move |s, _, _, cx| {
                                                if s.base
                                                    .as_ref()
                                                    .and_then(|v| v.edit.as_ref())
                                                    .is_some_and(|e| {
                                                        !e.composing(cx)
                                                            && stage
                                                                .ptr_eq(&Arc::downgrade(&e.stage))
                                                    })
                                                {
                                                    s.load_base_history(Some(i), cx);
                                                }
                                            })),
                                    )
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&panel.scroll)
                    .flex_1()
                    .min_h_0()
                    .w_full(),
                );
        }
        area.child(actions)
    }
}
