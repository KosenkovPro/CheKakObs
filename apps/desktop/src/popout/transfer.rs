use super::*;
use crate::layout::reading_search::Saved;
use gpui_component::menu::PopupMenu;
use std::rc::Rc;

impl Tab {
    pub(crate) fn reading_view_at(
        &self,
        position: &vault::DetachedReading,
        cx: &App,
    ) -> vault::View {
        let mut view = self.capture(&self.e, cx);
        view.reading = Some(true);
        view.reading_anchor = position.anchor;
        view.reading_y = position.y;
        view.reading_folds = position.folds.clone();
        view
    }

    // The main pane can be a preview of a detached writer. Only the source
    // window knows whether the actual tab being moved is reading or editing.
    pub(crate) fn moving_view(&self, cx: &mut App) -> Option<vault::View> {
        if self.e.read(cx).is_composing() {
            return None;
        }
        let Some(h) = self.popout else {
            return Some(self.capture(&self.e, cx));
        };
        h.update(cx, |_, w, cx| {
            let surface = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
            let p = surface.read(cx);
            p.returning_view(self, cx)
        })
        .ok()
        .flatten()
    }

    pub(super) fn install_moving_views(
        h: AnyWindowHandle,
        views: Vec<(&Tab, vault::View)>,
        mut search: Option<(EntityId, Saved)>,
        mut selection: Option<MovingSelection>,
        cx: &mut App,
    ) -> bool {
        h.update(cx, |_, w, cx| {
            let Ok(surface) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
                return false;
            };
            surface.update(cx, |p, cx| {
                if p.blank.input.read(cx).is_composing()
                    || p.search.input.read(cx).is_composing()
                    || p.reader_find.as_ref().is_some_and(|f| f.composing(cx))
                    || !p.guard_field_close(cx)
                {
                    return false;
                }
                // Rebuild window-bound focus and page jobs. A rapid round trip
                // can precede the next render that would prune the old reader.
                for (tab, view) in views {
                    let id = tab.e.entity_id();
                    p.readers.remove(&id);
                    if view.reading == Some(true) {
                        let mut r = reader::Reader::new(
                            view.path.clone(),
                            tab.e.read(cx),
                            cx.focus_handle(),
                        );
                        if search.as_ref().is_some_and(|(owner, _)| *owner == id) {
                            r.moving_search = search.take().map(|(_, saved)| saved);
                        }
                        if selection.as_ref().is_some_and(|(owner, _)| *owner == id) {
                            r.moving_selection = selection.take().map(|(_, selected)| selected);
                        }
                        r.defer_restore(view);
                        p.readers.insert(id, r);
                    }
                    tab.open_window_reader.set(false);
                }
                cx.notify();
                true
            })
        })
        .unwrap_or(false)
    }
}

pub(crate) type MovingSelection = (EntityId, Arc<reading::selection::MovedSelection>);

impl Popout {
    pub(super) fn returning_selection(
        &self,
        d: &Desk,
        tab: &Tab,
        cx: &App,
    ) -> Option<MovingSelection> {
        let id = tab.e.entity_id();
        let reader = self.readers.get(&id)?;
        if let Some(selected) = &reader.moving_selection {
            return reader
                .pending_view_matches(tab)
                .then(|| (id, selected.clone()));
        }
        if self.id != Some(id)
            || self.blank.active.is_some()
            || !reader.current_for(tab, cx)
            || reader.revision != tab.n.rev
        {
            return None;
        }
        Some((
            id,
            self.reader_selection
                .for_move(d, &reader.sources, &reader.rows)?,
        ))
    }

    pub(super) fn returning_view(&self, tab: &Tab, cx: &App) -> Option<vault::View> {
        let id = tab.e.entity_id();
        if tab.e.read(cx).is_composing()
            || self.search.input.read(cx).is_composing()
            || self.blank.input.read(cx).is_composing()
            || self
                .field_sheet
                .as_ref()
                .is_some_and(|sheet| sheet.source.id == id)
            || self
                .reader_find
                .as_ref()
                .is_some_and(|f| f.owner == id && f.composing(cx))
        {
            return None;
        }
        if let Some(reader) = self.readers.get(&id) {
            if reader.after_task.is_some() {
                return None;
            }
            return Some(tab.reading_view_at(&reader.snapshot(tab, cx)?, cx));
        }
        let mut view = tab.capture(&tab.e, cx);
        view.reading = Some(tab.open_window_reader.get());
        Some(view)
    }
}

impl Desk {
    pub(crate) fn moving_selection(&self, tab: &Tab, cx: &mut App) -> Option<MovingSelection> {
        if let Some(h) = tab.popout {
            return h
                .update(cx, |_, w, cx| {
                    let surface = Root::read(w, cx).view().clone().downcast::<Popout>().ok()?;
                    surface.read(cx).returning_selection(self, tab, cx)
                })
                .ok()
                .flatten();
        }
        if !tab.reading
            || self.embeds.root_revision != tab.n.rev
            || self.visible_note().is_none_or(|t| t.e != tab.e)
        {
            return None;
        }
        Some((
            tab.e.entity_id(),
            self.reader_selection
                .for_move(self, &self.embeds.sources, &self.page)?,
        ))
    }

    pub(crate) fn accept_moved_selection(&mut self, moved: Option<MovingSelection>) {
        if let Some((id, selected)) = moved
            && self.visible_note().is_some_and(|t| {
                t.e.entity_id() == id
                    && t.popout.is_none()
                    && t.reading
                    && t.n.rev == self.embeds.root_revision
            })
            && let Some(selection) = selected.restore(self, &self.embeds.sources, &self.page)
        {
            self.reader_selection = selection;
        }
    }

    pub(crate) fn moving_reader_search(
        &self,
        tab: &Tab,
        view: &vault::View,
        cx: &mut App,
    ) -> Option<(EntityId, Saved)> {
        if view.reading != Some(true) {
            return None;
        }
        let id = tab.e.entity_id();
        let search = if let Some(h) = tab.popout {
            snapshot_reading_search(h, tab, cx)?
        } else {
            self.reader_find
                .as_ref()
                .filter(|f| f.owner == id)?
                .snapshot(cx)?
        };
        Some((id, Saved::new(view, search)))
    }

    pub(crate) fn accept_reader_search(
        &mut self,
        moved: Option<(EntityId, Saved)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((id, saved)) = moved
            && self
                .visible_note()
                .is_some_and(|t| t.e.entity_id() == id && t.popout.is_none())
            && !self.reader_find.as_ref().is_some_and(|f| f.composing(cx))
        {
            crate::layout::reading_search::restore(self, vec![(0, saved)], w, cx);
        }
    }

    pub(crate) fn guard_move_note(&mut self, id: EntityId, cx: &mut Context<Self>) -> bool {
        if self
            .reader_find
            .as_ref()
            .is_some_and(|f| f.owner == id && f.composing(cx))
        {
            return false;
        }
        if let Some(block) = self.window_blocks.get(&id)
            && block.blocks.unfinished_input()
        {
            return self.guard_base_blocks(Some(block.window), cx);
        }
        if self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.e.entity_id() == id)
            && self.embeds.bases.unfinished_input()
        {
            return self.guard_base_blocks(None, cx);
        }
        true
    }
}

pub(super) fn menu(
    menu: PopupMenu,
    weak: &WeakEntity<Popout>,
    source: AnyWindowHandle,
    tab: palette::Target,
    cx: &App,
) -> PopupMenu {
    let pick = match tab {
        palette::Target::Editor(id) => tab_search::WindowTab::Editor(id),
        palette::Target::Blank(i) => tab_search::WindowTab::Blank(i),
    };
    let Ok((owner, desk)) = weak.read_with(cx, |p, _| (p.owner, p.desk.clone())) else {
        return menu;
    };
    move_menu(menu, owner, &desk, source, pick, cx)
}

pub(crate) fn move_menu(
    mut menu: PopupMenu,
    owner: AnyWindowHandle,
    desk: &WeakEntity<Desk>,
    source: AnyWindowHandle,
    pick: tab_search::WindowTab,
    cx: &App,
) -> PopupMenu {
    let mut views = tab_search::Views::default();
    let Ok(Some((index, options))) = desk.read_with(cx, |d, _| views.menu_moves(d, source, pick))
    else {
        return menu;
    };
    let snapshot = Rc::new(std::cell::RefCell::new(Some(views)));
    for (title, target) in options {
        let snapshot = snapshot.clone();
        let desk = desk.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, _, cx| {
            let Some(mut views) = snapshot.borrow_mut().take() else { return };
            let desk = desk.clone();
            // The common transfer path checks all popouts, including this one.
            // Wait until the popup and the source window have released their borrows.
            cx.defer(move |cx| {
                let _ = owner.update(cx, |_, w, cx| {
                    let _ = desk.update(cx, |d, cx| {
                        if views.move_from_menu(d, index, target, w, cx).is_err() {
                            d.status = d.appearance.language.text(
                                "Перенос не выполнен. Проверьте вкладки и завершите редактирование полей",
                                "Could not move tab. Check the tabs and finish editing fields",
                            ).into();
                            cx.notify();
                        }
                    });
                });
            });
        }));
    }
    menu
}
