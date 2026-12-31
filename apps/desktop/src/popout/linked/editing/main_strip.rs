use super::*;

// A note and a linked view each occupy one document position. Rebuilding
// just these positions leaves the interleaved file ranks unchanged.
struct MainStrip {
    paths: Vec<String>,
    blanks: Vec<bool>,
    slots: vault::EmptySlots,
    links: BTreeMap<usize, Rc<Linked>>,
    quick_tabs: BTreeMap<usize, tabs::QuickTab>,
}

impl MainStrip {
    fn plan(d: &Desk, incoming: &Rc<Linked>, previous: Rc<Linked>) -> vault::Result<Self> {
        let notes = d.group_tabs();
        let mut out = Self {
            paths: vec![],
            blanks: vec![],
            slots: Default::default(),
            links: Default::default(),
            quick_tabs: Default::default(),
        };
        let mut promoted = false;
        for pos in 0..notes.len() + d.empty_tabs.len() {
            let logical = d.empty_slots.logical(pos, notes.len(), 0);
            let link = if let Some(t) = notes.get(logical) {
                if t.e.entity_id() != incoming.source {
                    out.paths.push(t.n.path.clone());
                    continue;
                }
                Some(previous.clone())
            } else {
                let slot = logical - notes.len();
                let link = d.main_links[0].links.get(&slot);
                if link.is_some_and(|l| Rc::ptr_eq(l, incoming)) {
                    if promoted || d.empty_tabs.get(slot) != Some(&true) {
                        return Err("Изменился порядок связанных вкладок".into());
                    }
                    out.paths.push(previous.path.clone());
                    promoted = true;
                    continue;
                }
                if let Some(q) = d.main_links[0].quick_tabs.get(&slot) {
                    out.quick_tabs.insert(out.blanks.len(), q.clone());
                }
                link.cloned()
            };
            out.slots.insert(out.paths.len());
            if let Some(link) = link {
                out.links.insert(out.blanks.len(), link);
            }
            out.blanks.push(false);
        }
        if !promoted || out.paths.iter().filter(|p| **p == previous.path).count() != 1 {
            return Err("Связанная вкладка уже перемещена".into());
        }
        out.slots.retain_notes(out.paths.len());
        Ok(out)
    }

    fn apply(self, d: &mut Desk) {
        d.empty_tabs = self.blanks;
        d.empty_slots = self.slots;
        d.main_links[0].links = self.links;
        d.main_links[0].quick_tabs = self.quick_tabs;
        if let Some(p) = &mut d.split {
            p.state.current = self.paths;
        } else {
            d.order_tabs(self.paths);
        }
    }
}

impl Linked {
    pub(super) fn from_position(
        source: EntityId,
        mut view: vault::View,
        pinned: bool,
        before: &gpui_component::input::Rope,
    ) -> Rc<Self> {
        view.reading = Some(false);
        view.reading_folds = None;
        view.reading_anchor = None;
        view.reading_y = 0;
        view.pinned = pinned;
        Rc::new(Self {
            visit_id: Self::serial(None),
            source,
            pinned: pinned.into(),
            path: view.path.clone(),
            mirror: Default::default(),
            saved: RefCell::new(Some(view)),
            baseline: RefCell::new(Some(before.clone())),
        })
    }
}

impl Desk {
    pub(crate) fn edit_main_link(
        &mut self,
        target: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.try_edit_main_link(target, w, cx);
    }

    pub(crate) fn try_edit_main_link(
        &mut self,
        target: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.guard_file_edit(cx) {
            return false;
        }
        let result = self.promote_main_link(target, w, cx);
        cx.notify();
        if let Err(message) = result {
            self.status = message;
            return false;
        }
        true
    }

    fn check_link_writer(&self, id: EntityId, cx: &App) -> vault::Result<&Tab> {
        let t = self.link_source(id).ok_or("Исходная заметка недоступна")?;
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.slides.is_some()
            || self.picker.is_some()
            || t.opening
            || t.e.read(cx).is_composing()
            || !t.e.read(cx).is_editable()
            || t.popout
                .is_some_and(|h| self.window_slides.contains_key(&h.window_id()))
        {
            return Err("Завершите ввод или действие в исходном окне".into());
        }
        if t.conflict.is_some() || self.v.changed(&t.n.path, &t.n.rev) {
            return Err(format!(
                "Сначала обновите заметку или разрешите конфликт · {}",
                t.n.path
            ));
        }
        Ok(t)
    }

    fn promote_main_link(
        &mut self,
        target: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let incoming = self
            .pane_link(target)
            .cloned()
            .ok_or("Связанная вкладка закрыта")?;
        let id = incoming.source;
        if self.tabs.iter().any(|t| t.e.read(cx).is_composing()) {
            return Err("Завершите ввод текста".into());
        }
        if !self.finish_periodic(cx) {
            return Err(self.status.clone());
        }
        let original = self.check_link_writer(id, cx)?;
        if let Some(h) = original.popout
            && !h
                .update(cx, |_, other, cx| {
                    Root::read(other, cx)
                        .view()
                        .clone()
                        .downcast::<Popout>()
                        .is_ok_and(|v| v.read(cx).can_transfer(cx))
                })
                .unwrap_or(false)
        {
            return Err("Завершите действие в отдельном окне редактора".into());
        }
        // Activating a branch can swap the two primary roles and restore a
        // different native selection. Capture that selection after the swap.
        if !target.focus(self, w, cx)
            || !self
                .selected_link(false)
                .is_some_and(|l| Rc::ptr_eq(l, &incoming))
        {
            return Err("Не удалось активировать связанную вкладку".into());
        }
        let t = self.check_link_writer(id, cx)?;
        let editor = t.e.clone();
        let path = t.n.path.clone();
        let here = self
            .duplicate_view(id, Some(&incoming), cx)
            .ok_or("Не удалось получить позицию связанного вида")?;
        let mut previous = t.capture(&editor, cx);
        previous.revision.clone_from(&here.revision);
        let mut main = if t.popout.is_some() {
            t.capture_main(cx)
        } else {
            previous.clone()
        };
        main.revision.clone_from(&here.revision);
        if (t.reading || t.popout.is_some())
            && let Some((at, _)) = t.reading_scroll.capture(editor.read(cx).text())
        {
            main.set_text_anchor(Some((at, 0)));
            main.scroll = (0, 0);
        }
        let plan = MainStrip::plan(
            self,
            &incoming,
            Linked::from_position(id, main, t.pinned, editor.read(cx).text()),
        )?;
        let index = if self.linked_sources.contains_key(&id) {
            self.tabs.len()
        } else {
            self.tabs
                .iter()
                .position(|t| t.e == editor)
                .ok_or("Редактор уже перемещён")?
        };
        let old = if let Some(h) = t.popout {
            let anchor = h
                .update(cx, |_, other, cx| {
                    let view = Root::read(other, cx)
                        .view()
                        .clone()
                        .downcast::<Popout>()
                        .ok()?;
                    view.read(cx)
                        .readers
                        .get(&id)
                        .map(|r| r.scroll.capture(editor.read(cx).text()))
                })
                .map_err(|_| "Окно редактора закрыто")?;
            if let Some(anchor) = anchor {
                previous.set_text_anchor(anchor.map(|(at, _)| (at, 0)));
                previous.scroll = (0, 0);
            }
            let link =
                Linked::from_position(id, previous, t.window_pinned(), editor.read(cx).text());
            let strip = Strip::plan(self, h, id, Some(link), None)?;
            strip.release_focus(h, &editor, cx)?;
            Some((h, strip))
        } else {
            None
        };
        // All fallible operations are complete. Reuse the canonical entity,
        // including its undo stack, pending draft and revision.
        if let Some((h, strip)) = old {
            strip.apply(self, h);
        }
        if let Some(t) = self.linked_sources.remove(&id) {
            self.tabs.push(t);
        }
        self.active = index;
        let writer = &mut self.tabs[index];
        writer.clear_popout();
        writer.reading = false;
        writer.pinned = incoming.pinned.get();
        writer.outline.clear_restore();
        writer.live.queue_folds(&here, editor.read(cx));
        plan.apply(self);
        groups::restore_editor(&editor, &here, cx);
        self.tab_menu = false;
        self.open(path, w, cx);
        self.preview_draft(&editor, cx);
        Ok(())
    }
}
