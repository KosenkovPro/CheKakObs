use super::*;

pub(crate) type Sources = vault::graph::MissingSources;

pub(crate) fn filtered<'a>(
    sources: &'a Sources,
    query: &str,
) -> impl Iterator<Item = &'a vault::graph::MissingSource> {
    let query = query.to_lowercase();
    sources.values().filter(move |s| {
        query.is_empty()
            || s.source().to_lowercase().contains(&query)
            || s.card_id()
                .is_some_and(|id| id.to_lowercase().contains(&query))
    })
}

pub(crate) fn label(source: &vault::graph::MissingSource) -> String {
    match source.card_id() {
        Some(id) => format!(
            "{} · {} {id}",
            source.source(),
            if source.kind() == "canvasFile" {
                "файл"
            } else {
                "текст"
            }
        ),
        None => source.source().to_owned(),
    }
}

pub(crate) fn details(source: &vault::graph::MissingSource) -> serde_json::Value {
    serde_json::json!({"source":source.source(),"kind":source.kind(),"cardId":source.card_id(),"target":source.target()})
}

impl Desk {
    pub(super) fn click_missing_node(
        &mut self,
        position: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = &self.graph else { return };
        if g.loading || g.error.is_some() || g.frame < g.layout.frames.len() || g.busy(cx) {
            return;
        }
        let Some(index) = &g.index else { return };
        let sources = index.missing_sources(&g.layout, position);
        if let Some(host) = &self.graph_host {
            let key = host.key.clone();
            let job = Arc::downgrade(&g.cancel);
            host.route(
                move |owner, w, cx| {
                    let Some(child) = owner.graph_windows.get(&key).map(|l| l.view.clone()) else {
                        return;
                    };
                    if !child
                        .read(cx)
                        .graph
                        .as_ref()
                        .is_some_and(|g| job.ptr_eq(&Arc::downgrade(&g.cancel)))
                    {
                        return;
                    }
                    if let Err(message) = owner.prepare_graph_note(sources, w, cx) {
                        child.update(cx, |d, cx| {
                            d.status = message.into();
                            cx.notify()
                        });
                    }
                },
                cx,
            );
        } else if let Err(message) = self.prepare_graph_note(sources, w, cx) {
            self.status = message.into();
            cx.notify();
        }
    }

    pub(super) fn prepare_graph_note(
        &mut self,
        mut sources: Sources,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.mcp_dialog_open() || self.jump_busy(cx) || !self.workspace.graph {
            return Err("Завершите текущую операцию");
        }
        if !self.workspace.canvas {
            sources.retain(|_, s| s.card_id().is_none());
        }
        match sources.len() {
            0 => return Err("Нет видимых ссылок из заметок или карточек Canvas"),
            1 => self.review_graph_note(&sources.pop_first().unwrap().1, w, cx)?,
            _ => {
                self.start_picker(picker::Mode::GraphSources(sources), w, cx);
                if !matches!(
                    self.picker.as_ref().map(|p| &p.mode),
                    Some(picker::Mode::GraphSources(_))
                ) {
                    return Err("Не удалось открыть список исходных заметок");
                }
            }
        }
        w.activate_window();
        cx.notify();
        Ok(())
    }

    pub(crate) fn review_graph_note(
        &mut self,
        source: &vault::graph::MissingSource,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let plan = source
            .plan(&self.v)
            .map_err(|_| "Проверьте ссылку и доступность пути, затем обновите граф")?;
        if !self.graph_plan_current(&plan, cx) {
            return Err("Завершите правку исходного документа и обновите граф");
        }
        let name = if plan.destination().contains('/') {
            plan.destination().to_owned()
        } else {
            format!("./{}", plan.destination())
        };
        self.start_picker(picker::Mode::NewNote, w, cx);
        let picker = self
            .picker
            .as_mut()
            .filter(|p| matches!(p.mode, picker::Mode::NewNote))
            .ok_or("Не удалось открыть форму")?;
        picker.graph_plan = Some(plan);
        picker
            .input
            .update(cx, |field, cx| field.set_value(name, w, cx));
        Ok(())
    }

    pub(crate) fn graph_plan_current(&self, plan: &vault::graph::MissingPlan, cx: &App) -> bool {
        if self.move_progress.is_some() || self.review.is_some() {
            return false;
        }
        if plan.link().card_id().is_some() {
            let current = |board: &board::View| board.graph_source_current(plan.revision());
            return self.workspace.canvas
                && self
                    .board
                    .as_ref()
                    .filter(|v| v.path == plan.source())
                    .is_none_or(current)
                && self.files_out.get(plan.source()).is_none_or(|link| {
                    link.view
                        .read(cx)
                        .board
                        .as_ref()
                        .is_some_and(|v| v.path == plan.source() && current(v))
                });
        }
        self.workspace.graph
            && self
                .tabs
                .iter()
                .chain(self.linked_sources.values())
                .filter(|t| t.n.path == plan.source())
                .all(|t| {
                    let e = t.e.read(cx);
                    !t.opening
                        && t.conflict.is_none()
                        && !e.is_composing()
                        && t.n.rev == plan.revision()
                        && self
                            .v
                            .buffer_revision(&t.n, &e.value())
                            .is_ok_and(|r| r == plan.revision())
                })
    }
}
