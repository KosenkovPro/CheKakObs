use super::*;

// The request belongs to one parse. A new source drops it together with the task.
pub(crate) struct Enter<T = bool> {
    input: Entity<InputState>,
    query: String,
    window: AnyWindowHandle,
    action: T,
    cancelled: std::rc::Rc<std::cell::Cell<bool>>,
    _change: Subscription,
    _activation: Subscription,
}
impl<T: 'static> Enter<T> {
    pub(crate) fn new<V: 'static>(
        input: &Entity<InputState>,
        action: T,
        w: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        use gpui_component::input::InputEvent;
        let cancelled = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = cancelled.clone();
        let change = cx.subscribe(input, move |_, _, ev: &InputEvent, _| {
            if matches!(ev, InputEvent::Change | InputEvent::Blur) {
                flag.set(true);
            }
        });
        let flag = cancelled.clone();
        let activation = cx.observe_window_activation(w, move |_, w, _| {
            if !w.is_window_active() {
                flag.set(true);
            }
        });
        Self {
            input: input.clone(),
            query: input.read(cx).value().to_string(),
            window: w.window_handle(),
            action,
            cancelled,
            _change: change,
            _activation: activation,
        }
    }
    pub(crate) fn dispatch<V: 'static>(
        self,
        cx: &mut Context<V>,
        run: impl FnOnce(&mut V, &Entity<InputState>, T, &mut Window, &mut Context<V>) + 'static,
    ) {
        let owner = cx.weak_entity();
        cx.defer(move |cx| {
            // Keep cancellation subscriptions alive until the window callback runs.
            let request = self;
            let _ = request.window.update(cx, |_, w, cx| {
                let input = request.input.read(cx);
                if request.cancelled.get()
                    || !w.is_window_active()
                    || !input.focus_handle(cx).is_focused(w)
                    || input.is_composing()
                    || input.value().as_ref() != request.query
                {
                    return;
                }
                let _ = owner.update(cx, |d, cx| run(d, &request.input, request.action, w, cx));
            });
        });
    }
}

// A background search can outlive the pane or tab where Enter was pressed.
pub(crate) struct Origin {
    group: Arc<()>,
    editor: Option<EntityId>,
    blank: Option<usize>,
    link: Option<u64>,
    file: Option<String>,
    graph: bool,
}
impl Origin {
    pub(crate) fn capture(d: &Desk) -> Self {
        Self {
            group: d.main_links[0].group.clone(),
            editor: d.visible_note().map(|t| t.e.entity_id()),
            blank: d.empty_index(),
            link: d.selected_link(false).map(|l| l.visit_id),
            file: d.active_file_path(),
            graph: d.graph.is_some(),
        }
    }
    pub(crate) fn current(&self, d: &Desk) -> bool {
        Arc::ptr_eq(&self.group, &d.main_links[0].group)
            && self.editor == d.visible_note().map(|t| t.e.entity_id())
            && self.blank == d.empty_index()
            && self.link == d.selected_link(false).map(|l| l.visit_id)
            && self.file == d.active_file_path()
            && self.graph == d.graph.is_some()
    }
}
