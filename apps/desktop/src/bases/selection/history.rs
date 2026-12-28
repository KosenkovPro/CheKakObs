use super::*;
use vault::bases::RangeHistory;

#[derive(Default)]
pub(crate) struct PropertySteps {
    entries: std::collections::VecDeque<Step>,
    bytes: usize,
}

#[derive(Clone)]
pub(super) struct Step {
    pub(super) redo: bool,
    entry: Arc<RangeHistory>,
}

impl PropertySteps {
    fn latest(&self, path: &str, doc: &Document, redo: bool) -> Option<&Step> {
        self.entries
            .iter()
            .rev()
            .find(|step| step.redo == redo && step.entry.matches(path, doc))
    }
    pub(in crate::bases) fn state(&self, path: &str, doc: &Document) -> Value {
        let mut counts = [0usize; 2];
        for step in &self.entries {
            if step.entry.matches(path, doc) {
                counts[step.redo as usize] += 1;
            }
        }
        json!({"undo":counts[0],"redo":counts[1]})
    }
    pub(super) fn current(&self, expected: &Step) -> bool {
        self.entries
            .iter()
            .rev()
            .find(|s| s.redo == expected.redo && s.entry.same_source(&expected.entry))
            .is_some_and(|s| Arc::ptr_eq(&s.entry, &expected.entry))
    }
    pub(in crate::bases) fn record_cell(&mut self, entry: RangeHistory) {
        self.record(entry, None)
    }
    pub(super) fn record(&mut self, entry: RangeHistory, prior: Option<&Step>) {
        self.entries.retain(|s| {
            let remove = match prior {
                Some(step) => Arc::ptr_eq(&step.entry, &s.entry),
                None => s.redo && s.entry.same_source(&entry),
            };
            if remove {
                self.bytes -= s.entry.bytes();
            }
            !remove
        });
        self.bytes += entry.bytes();
        self.entries.push_back(Step {
            redo: prior.is_some_and(|p| !p.redo),
            entry: Arc::new(entry),
        });
        while self.entries.len() > 64 || self.bytes > 32 * 1024 * 1024 {
            if let Some(first) = self.entries.pop_front() {
                self.bytes -= first.entry.bytes();
            }
        }
    }
}

impl Desk {
    pub(super) fn plan_history(
        &self,
        at: Location,
        redo: bool,
        cx: &App,
    ) -> vault::Result<PastePlan> {
        let (view, owner) = self.range_view(at, cx)?;
        if view.source || !view.mcp_idle() || view.checking {
            return Err("Дождитесь обновления базы".into());
        }
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Обновите базу")?;
        let source = if doc.file_revision().is_some() {
            &view.path
        } else {
            &owner.as_ref().ok_or("Откройте блок")?.origin
        };
        let step = self
            .property_steps
            .latest(source, doc, redo)
            .ok_or("Нет доступной правки в истории свойств")?;
        let mut patch = step.entry.plan(&self.v, source, doc)?;
        if let Some(host) = &owner {
            for (path, revision) in &host.route {
                patch.bind_owner(path, revision)?;
            }
        }
        let plan = PastePlan {
            at,
            owner,
            path: view.path.clone(),
            editor: None,
            generation: Arc::downgrade(&view.generation),
            token: view.mcp_token(doc.file_revision().unwrap_or_default()),
            history: Some(step.clone()),
            patch,
        };
        self.check_paste(&plan, cx)?;
        Ok(plan)
    }

    pub(in crate::bases) fn preview_history(
        &mut self,
        at: Location,
        redo: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.plan_history(at, redo, cx) {
            Ok(plan) => {
                if let Some(v) = self.panel_mut(at, &plan.generation) {
                    v.paste = Some(std::rc::Rc::new(plan));
                    if let Some(s) = &v.selection {
                        s.focus.focus(w, cx)
                    } else if at.is_some() {
                        v.history_focus
                            .get_or_insert_with(|| cx.focus_handle())
                            .focus(w, cx);
                    } else {
                        self.view_focus.focus(w, cx);
                    }
                }
            }
            Err(error) => self.status = error,
        }
        cx.notify();
    }

    pub(in crate::bases) fn history_buttons(
        &self,
        mut bar: Div,
        view: &View,
        at: Location,
        doc: &Document,
        cx: &Context<Self>,
    ) -> Div {
        let path = if doc.file_revision().is_some() {
            &view.path[..]
        } else {
            let Some((host, row)) = at else { return bar };
            let Some(origin) = self.range_blocks(host).and_then(|b| b.range_origin(row)) else {
                return bar;
            };
            origin
        };
        let lang = self.appearance.language;
        for (redo, id, symbol, label) in [
            (
                false,
                "undo-properties",
                "↶",
                lang.text("Отменить правку свойств", "Undo property edit"),
            ),
            (
                true,
                "redo-properties",
                "↷",
                lang.text("Повторить правку свойств", "Redo property edit"),
            ),
        ] {
            let Some(step) = self.property_steps.latest(path, doc, redo).cloned() else {
                continue;
            };
            let act = self.range_handler(view, at);
            let tint = self.chrome_hover();
            bar = bar.child(
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label)
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .rounded_md()
                    .hover(move |d| d.bg(tint))
                    .child(symbol)
                    .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        cx.stop_propagation();
                        if desk.property_steps.current(&step) {
                            act(desk, Change::History(redo), w, cx)
                        }
                    })),
            );
        }
        bar
    }
}
