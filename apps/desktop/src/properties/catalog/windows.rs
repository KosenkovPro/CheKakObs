use super::*;
impl Desk {
    pub(super) fn catalog_owner(&self, w: &Window) -> Option<WindowId> {
        let h = w.window_handle();
        self.has_window(h).then_some(h.window_id())
    }
    pub(super) fn focus_catalog_source(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.has_window(w.window_handle()) {
            self.focus_window_note(w, cx)
        } else {
            self.focus_document(w, cx)
        }
    }
    pub(super) fn open_catalog_note(
        &mut self,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_window(w.window_handle()) {
            self.defer_catalog_action(w, None, Some(path), cx)
        } else {
            self.action(Cmd::Open(path), w, cx)
        }
    }
    pub(crate) fn catalog_window_focused(&self, w: &Window, cx: &App) -> bool {
        let id = w.window_handle().window_id();
        self.window_mentions.get(&id).is_some_and(|r| {
            r.shows(RightTab::Properties)
                && r.catalog.active
                && (r
                    .catalog
                    .input
                    .as_ref()
                    .is_some_and(|q| q.read(cx).focus_handle(cx).is_focused(w))
                    || self.sidebar.catalog.batch_owner == Some(id)
                        && self
                            .sidebar
                            .catalog
                            .batch
                            .as_ref()
                            .is_some_and(|b| b.input.read(cx).focus_handle(cx).is_focused(w)))
        })
    }
    pub(crate) fn sync_window_catalog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let id = w.window_handle().window_id();
        let Some(r) = self.window_mentions.get_mut(&id) else {
            return;
        };
        if !r.catalog.active || !r.shows(RightTab::Properties) || !self.workspace.properties {
            if r.catalog.data.is_some() {
                r.catalog.invalidate();
                r.catalog.parked = r.catalog.snapshot_position();
                r.catalog.data = None;
                r.catalog.shared_epoch = 0;
                r.catalog.indices.clear();
                r.catalog.unused.clear();
                r.catalog.cursor.select(None);
                r.catalog.expanded = None;
            }
            return;
        }
        let p = &mut r.catalog;
        if p.input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(
                        self.appearance
                            .language
                            .text("Найти свойство в хранилище", "Find property in vault"),
                    )
                    .default_value(std::mem::take(&mut p.initial_query))
            });
            cx.subscribe(
                &input,
                move |d, q, ev: &gpui_component::input::InputEvent, cx| {
                    if matches!(ev, gpui_component::input::InputEvent::Change)
                        && let Some(r) = d.window_mentions.get_mut(&id)
                        && r.catalog.input.as_ref() == Some(&q)
                    {
                        r.catalog.filter(&d.workspace, cx);
                        cx.notify();
                    }
                },
            )
            .detach();
            p.input = Some(input);
        }
        let index = &self.sidebar.catalog;
        p.token = index
            .token
            .clone()
            .filter(|_| index.watch.is_some() || matches!(index.data, Some(Err(_))));
        p.watch = index.watch.clone();
        if p.shared_epoch != index.epoch
            && let Some(data) = &index.data
        {
            p.replace(data.clone(), &self.workspace, cx);
            p.shared_epoch = index.epoch;
        }
    }
}
