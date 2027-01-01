use super::*;
mod correction;
mod editing;
pub(crate) use correction::Correction;
mod marker;
mod task;

pub(crate) enum MarkerAction {
    Toggle(task::Intent),
    Navigate(marker::Visit),
}
mod table;
use std::{cell::RefCell, rc::Rc};
pub(crate) use table::Pending as LinkedTableEdit;

// A linked tab occupies a pathless slot, never a second Desk::tabs entry.
// Only the original EditorState participates in saving, drafts and undo.
pub(crate) struct Linked {
    pub(crate) visit_id: u64,
    pub source: EntityId,
    pub(crate) pinned: std::cell::Cell<bool>,
    path: String,
    mirror: RefCell<Option<Mirror>>,
    saved: RefCell<Option<vault::View>>,
    // Newly demoted views have no mirror yet. Share a cheap text snapshot
    // until first display, never in the closed-tab stack or session file.
    baseline: RefCell<Option<gpui_component::input::Rope>>,
}
// A slot index alone can refer to a different view after a reorder, even
// when both views display the same source. Don't keep an editor alive for a menu.
#[derive(Clone, Default)]
pub(crate) struct SlotIdentity {
    group: std::sync::Weak<()>,
    link: std::rc::Weak<Linked>,
    query: std::rc::Weak<RefCell<vault::QuickTab>>,
}

impl SlotIdentity {
    // For restoring a highlight only. Dispatch still requires the complete slot identity.
    pub(crate) fn same_content(&self, other: &Self) -> bool {
        (self.link.strong_count() > 0 && self.link.ptr_eq(&other.link))
            || (self.query.strong_count() > 0 && self.query.ptr_eq(&other.query))
    }

    pub(crate) fn linked_view(&self) -> Option<Rc<Linked>> {
        self.link.upgrade()
    }

    pub(crate) fn at(row: &tabs::WindowRow, index: usize) -> Self {
        Self {
            group: Arc::downgrade(&row.group),
            link: row.links.get(&index).map(Rc::downgrade).unwrap_or_default(),
            query: row
                .quick_tabs
                .get(&index)
                .map(Rc::downgrade)
                .unwrap_or_default(),
        }
    }

    pub(crate) fn detached(d: &Desk, h: AnyWindowHandle, index: usize) -> Self {
        d.window_rows
            .get(&h.window_id())
            .map(|row| Self::at(row, index))
            .unwrap_or_default()
    }
}
impl PartialEq for SlotIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.group.ptr_eq(&other.group)
            && self.link.ptr_eq(&other.link)
            && self.query.ptr_eq(&other.query)
    }
}
impl Eq for SlotIdentity {}

struct Mirror {
    last_reference: std::cell::Cell<Option<usize>>,
    marker_press: RefCell<Option<(Point<Pixels>, marker::Visit)>>,
    task_press: RefCell<Option<(Point<Pixels>, task::Intent)>>,
    cards: Rc<live::MirrorCards>,
    styles: live::LinkedStyles,
    display: settings::EditorDisplay,
    editor: Entity<EditorState>,
    _subscription: Subscription,
}

impl Mirror {
    fn capture(&self, tab: &Tab, cx: &App) -> vault::View {
        let mut view = tab.capture(&self.editor, cx);
        view.reading_folds = None;
        view.table_anchor_right = self.styles.media().table_anchor.saved(self.editor.read(cx));
        view.editor_folds = self.styles.capture(&tab.live, self.editor.read(cx));
        view
    }
}

pub(crate) struct MirrorInput {
    styles: live::LinkedSource,
    source: Entity<EditorState>,
    restore: Option<vault::View>,
    display: settings::EditorDisplay,
}

impl Linked {
    // Keep the visit and the visible selection, but retire event handlers
    // and pending actions bound to the old writer.
    fn transfer_writer(&self, before: &Tab, target: EntityId, path: &str, cx: &App) -> Rc<Self> {
        let saved = match self.snapshot(before, cx) {
            vault::Visit::Linked { mut view, .. } => {
                view.path = path.to_owned();
                Some(*view)
            }
            _ => None,
        };
        Rc::new(Self {
            visit_id: self.visit_id,
            source: target,
            pinned: self.pinned.get().into(),
            path: path.to_owned(),
            mirror: Default::default(),
            saved: RefCell::new(saved),
            baseline: RefCell::new(Some(before.e.read(cx).committed_text().clone())),
        })
    }

    pub(crate) fn relocate_closed(link: &mut Rc<Self>, old: &str, new: &str) {
        let mut saved = link.saved.borrow().clone();
        let current = saved.as_ref().map_or(&link.path, |v| &v.path);
        let Some(path) = vault::relocated(current, old, new) else {
            return;
        };
        if let Some(v) = &mut saved {
            v.path.clone_from(&path);
        }
        *link = Rc::new(Self {
            visit_id: link.visit_id,
            source: link.source,
            pinned: link.pinned.get().into(),
            path,
            mirror: Default::default(),
            baseline: Default::default(),
            saved: RefCell::new(saved),
        });
    }
    // GPUI entity IDs are process-local. Keep a separate serial for layout
    // and navigation, and advance past restored serials on session reload.
    fn serial(saved: Option<u64>) -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if let Some(id) = saved.filter(|&id| id != 0) {
            if let Some(next) = id.checked_add(1) {
                NEXT.fetch_max(next, Ordering::Relaxed);
            }
            return id;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_micros() as u64);
        NEXT.fetch_max(now, Ordering::Relaxed);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn prepare(&self, d: &Desk, cx: &App) -> Option<MirrorInput> {
        let link = self;
        let Some(t) = d.link_source(link.source).filter(|t| !t.opening) else {
            link.discard_editor();
            return None;
        };
        let source = t.e.clone();
        let baseline = link.baseline.borrow_mut().take();
        let restore = link.saved.borrow_mut().take().and_then(|mut view| {
            let current = source.read(cx).committed_text();
            if let Some(before) = baseline {
                groups::track_ranges(&mut view, &before, current);
                Some(view)
            } else if t.n.path == view.path
                && d.v
                    .buffer_revision(&t.n, &current.to_string())
                    .ok()
                    .as_ref()
                    == Some(&view.revision)
            {
                Some(view)
            } else {
                None
            }
        });
        Some(MirrorInput {
            styles: t.live.linked_source(
                &source,
                &d.v,
                &t.n.path,
                d.appearance.light,
                d.appearance.note_font(),
            ),
            source,
            restore,
            display: settings::EditorDisplay::from(&d.workspace),
        })
    }
    pub(crate) fn sync_editor<T: 'static>(
        &self,
        input: MirrorInput,
        w: &mut Window,
        cx: &mut Context<T>,
    ) -> Entity<EditorState> {
        let MirrorInput {
            styles,
            source,
            restore,
            display,
        } = input;
        let link = self;
        let mut slot = link.mirror.borrow_mut();
        let mirror = slot.get_or_insert_with(|| {
            let text = source.read(cx).committed_text().to_string();
            let editor = cx.new(|cx| display.build(w, cx).replaceable(false).default_value(text));
            let styles = live::LinkedStyles::new(&editor, styles.clone(), cx);
            if let Some(view) = restore {
                styles.queue(&view, editor.read(cx));
                groups::restore_editor(&editor, &view, cx);
            }
            let subscription = cx.observe(&source, |_, _, cx| cx.notify());
            Mirror {
                last_reference: Default::default(),
                marker_press: Default::default(),
                task_press: Default::default(),
                cards: live::MirrorCards::new(editor.clone(), styles.media(), cx),
                styles,
                display,
                editor,
                _subscription: subscription,
            }
        });
        let editor = mirror.editor.clone();
        if display != mirror.display {
            editor.update(cx, |e, cx| display.update(mirror.display, e, w, cx));
            mirror.display = display;
        }
        if source.read(cx).committed_text() != editor.read(cx).text() {
            mirror.last_reference.set(None);
            mirror.marker_press.take();
            let after = source.read(cx).committed_text();
            let text = after.to_string();
            let field = editor.read(cx);
            let old = field.value();
            let saved = mirror.styles.before_reload(field, &old);
            let (map, folds) = reload::mirror_mapping(field.text(), after, &old, &text, saved);
            editor.update(cx, |e, cx| {
                reload::replace_with_map(e, Some(map), &old, &text, w, cx);
            });
            mirror.styles.after_reload(editor.read(cx), folds);
        }
        mirror.styles.sync(&editor, styles, cx);
        editor
    }
    pub(crate) fn play_at(&self, position: Point<Pixels>, cx: &App) -> Option<usize> {
        let mirror = self.mirror.borrow();
        let m = mirror.as_ref()?;
        m.styles.play_at(m.editor.read(cx), position)
    }

    pub(crate) fn sync_visuals(
        &self,
        desk: &Desk,
        host: live_media::PlayerHost,
        cx: &mut Context<Desk>,
    ) {
        if let Some(m) = self.mirror.borrow().as_ref() {
            m.styles.sync_visuals(&m.editor, desk, host, cx);
        }
    }

    pub(crate) fn cards(&self) -> Option<Rc<live::MirrorCards>> {
        self.mirror.borrow().as_ref().map(|m| m.cards.clone())
    }

    pub(crate) fn editor_container(
        self: &Rc<Self>,
        desk: WeakEntity<Desk>,
        run: impl Fn(&live::CardCommand, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let id = ("linked-note-body", self.visit_id);
        let body = self.mirror.borrow().as_ref().map_or_else(
            || div().id(id),
            |m| {
                let body = m
                    .styles
                    .table_keys(m.editor.downgrade(), desk.clone())
                    .id(id);
                m.styles
                    .fold_pointer(body, m.editor.downgrade(), desk.clone())
            },
        );
        let pointer = Rc::downgrade(self);
        let keyboard = pointer.clone();
        let action = pointer.clone();
        let handler = desk.clone();
        let owner = desk.clone();
        let clip_link = pointer.clone();
        let clip_desk = desk.clone();
        let clip = move |op, w: &mut Window, cx: &mut App| {
            let Some(link) = clip_link.upgrade() else {
                return;
            };
            if clip_desk
                .update(cx, |d, cx| link.table_clipboard(d, op, w, cx).is_some())
                .unwrap_or(false)
            {
                cx.stop_propagation();
                w.prevent_default();
            }
        };
        let copy = clip.clone();
        let cut = clip.clone();
        let paste = clip.clone();
        use gpui_component::input;
        use live_table::Cells;
        body.capture_action(move |_: &input::Copy, w, cx| copy(Cells::CopyRange, w, cx))
            .capture_action(move |_: &input::Cut, w, cx| cut(Cells::CutRange, w, cx))
            .capture_action(move |_: &input::Paste, w, cx| paste(Cells::PasteBlock, w, cx))
            .capture_action(move |_: &input::Delete, w, cx| clip(Cells::ClearContents, w, cx))
            .capture_key_down(move |ev, w, cx| {
                if !live::CardCommand::shortcut(ev) {
                    return;
                }
                let Some(link) = keyboard.upgrade() else {
                    return;
                };
                if ev.is_held {
                    return;
                }
                if owner
                    .update(cx, |d, cx| {
                        if hotkeys::chord(&ev.keystroke)
                            .is_some_and(|key| d.resolve_shortcut(&key).is_some())
                        {
                            return false;
                        }
                        link.table_menu(d, None, w, cx).is_some()
                            || link.cards().is_some_and(|cards| {
                                cards
                                    .menu_view(d, &link, cx)
                                    .is_some_and(|v| v.keyboard_card_menu(d, ev, w, cx))
                            })
                    })
                    .unwrap_or(false)
                {
                    cx.stop_propagation();
                    w.prevent_default();
                }
            })
            .capture_any_mouse_down(move |ev, w, cx| {
                if ev.button != MouseButton::Right {
                    return;
                }
                let Some(link) = pointer.upgrade() else {
                    return;
                };
                if desk
                    .update(cx, |d, cx| {
                        link.table_menu(d, Some(ev.position), w, cx).is_some()
                            || link.cards().is_some_and(|cards| {
                                cards
                                    .menu_view(d, &link, cx)
                                    .is_some_and(|v| v.card_menu(d, ev, w, cx))
                            })
                    })
                    .unwrap_or(false)
                {
                    cx.stop_propagation();
                    w.prevent_default();
                }
            })
            .on_action(move |cmd: &table::TableCommand, w, cx| {
                let Some(link) = action.upgrade() else { return };
                let _ = handler.update(cx, |d, cx| link.table_command(d, cmd, w, cx));
            })
            .on_action(run)
    }

    pub(crate) fn table_layer(
        &self,
        owner: WeakEntity<Desk>,
        lang: vault::UiLanguage,
        child: Option<(AnyWindowHandle, WeakEntity<Popout>)>,
    ) -> Option<AnyElement> {
        self.mirror.borrow().as_ref().map(|m| {
            let id = m.editor.entity_id();
            let handle = child.as_ref().map(|(h, _)| *h);
            m.styles.table_layer(
                self.source,
                m.editor.downgrade(),
                owner,
                lang,
                handle,
                move |message, cx| {
                    if let Some((_, view)) = &child {
                        let _ = view.update(cx, |p, cx| {
                            if p.link_focus == Some(id) {
                                p.format_error = message;
                                cx.notify();
                            }
                        });
                    }
                },
            )
        })
    }

    pub(crate) fn table_media(&self) -> Option<Rc<live_media::Media>> {
        self.mirror.borrow().as_ref().map(|m| m.styles.media())
    }

    pub(crate) fn property_form(&self, cx: &App) -> Option<live::LinkedForm> {
        self.mirror
            .borrow()
            .as_ref()
            .and_then(|m| m.styles.form(m.editor.read(cx)))
    }

    pub(crate) fn live_callout(&self, cx: &App) -> Option<serde_json::Value> {
        let mirror = self.mirror.borrow();
        let m = mirror.as_ref()?;
        let editor = m.editor.read(cx);
        if m.styles.preview(editor) != Some(true) {
            return None;
        }
        m.styles.media().panels.at_cursor(editor)
    }

    pub(crate) fn inline_preview(&self, cx: &App) -> Option<bool> {
        self.mirror
            .borrow()
            .as_ref()
            .and_then(|m| m.styles.preview(m.editor.read(cx)))
    }

    pub(crate) fn queue_folds(&self, view: &vault::View, cx: &App) {
        if let Some(m) = self.mirror.borrow().as_ref() {
            m.styles.queue(view, m.editor.read(cx));
        }
    }

    pub(crate) fn deferred_count(&self, cx: &App) -> usize {
        self.mirror
            .borrow()
            .as_ref()
            .map_or(0, |m| m.styles.deferred_count(m.editor.read(cx)))
    }

    pub(crate) fn restoring(&self) -> bool {
        self.mirror
            .borrow()
            .as_ref()
            .is_some_and(|m| m.styles.pending())
    }

    pub(crate) fn editor(&self) -> Option<Entity<EditorState>> {
        self.mirror.borrow().as_ref().map(|m| m.editor.clone())
    }

    pub(crate) fn path<'a>(&'a self, d: &'a Desk) -> &'a str {
        d.link_source(self.source)
            .map_or(self.path.as_str(), |t| t.n.path.as_str())
    }
    pub(crate) fn snapshot(&self, tab: &Tab, cx: &App) -> vault::Visit {
        let path = || {
            // Keep the pin without attributing the writer's selection to the mirror.
            let mut view = tab.capture(&tab.e, cx);
            view.editor_folds = None;
            view.table_anchor_right = None;
            view.selections = vec![(0, 0, false)];
            view.scroll = (0, 0);
            view.set_text_anchor(None);
            view.pinned = self.pinned.get();
            view.reading = Some(false);
            view.reading_folds = None;
            view.reading_anchor = None;
            view.reading_y = 0;
            vault::Visit::Linked {
                linked: self.visit_id,
                view: Box::new(view),
            }
        };
        let source = tab.e.read(cx);
        if tab.opening || source.is_composing() || source.value().as_ref() != tab.n.text {
            return path();
        }
        let mut view = if let Some(mirror) = self.mirror.borrow().as_ref() {
            let mut view = mirror.capture(tab, cx);
            // A hidden mirror can lag behind the saved source. Remap its ranges
            // against the same snapshot used for the canonical tab.
            view.reading_folds = None;
            view.reading_anchor = None;
            groups::track_ranges(&mut view, mirror.editor.read(cx).text(), source.text());
            view
        } else if let Some(mut saved) = self.saved.borrow().clone() {
            if let Some(before) = self.baseline.borrow().as_ref() {
                groups::track_ranges(&mut saved, before, source.text());
                saved.path.clone_from(&tab.n.path);
                saved.revision.clone_from(&tab.n.rev);
            } else if saved.path != tab.n.path || saved.revision != tab.n.rev {
                return path();
            }
            saved
        } else {
            return path();
        };
        view.live_override = tab.live_override;
        view.pinned = self.pinned.get();
        view.reading = Some(false);
        view.reading_folds = None;
        view.reading_anchor = None;
        view.reading_y = 0;
        vault::Visit::Linked {
            linked: self.visit_id,
            view: Box::new(view),
        }
    }

    pub(crate) fn park(
        &self,
        v: &Vault,
        tabs: &[Tab],
        parked: &std::collections::HashMap<EntityId, Tab>,
        cx: &App,
    ) {
        let baseline = self.baseline.borrow_mut().take();
        let mirror = self.mirror.borrow_mut().take();
        if mirror.is_none() && baseline.is_none() {
            return;
        }
        let Some(t) = parked
            .get(&self.source)
            .or_else(|| tabs.iter().find(|t| t.e.entity_id() == self.source))
        else {
            return;
        };
        let current = t.e.read(cx).committed_text();
        let Ok(revision) = v.buffer_revision(&t.n, &current.to_string()) else {
            return;
        };
        let mut view = if let Some(mirror) = mirror {
            let mut view = mirror.capture(t, cx);
            groups::track_ranges(&mut view, mirror.editor.read(cx).text(), current);
            view
        } else if let (Some(before), Some(mut saved)) = (baseline, self.saved.borrow().clone()) {
            groups::track_ranges(&mut saved, &before, current);
            saved.path.clone_from(&t.n.path);
            saved
        } else {
            return;
        };
        view.reading = Some(false);
        view.reading_folds = None;
        view.reading_anchor = None;
        view.reading_y = 0;
        view.pinned = self.pinned.get();
        view.revision = revision;
        view.live_override = t.live_override;
        self.saved.replace(Some(view));
    }

    pub(crate) fn discard_editor(&self) {
        self.mirror.borrow_mut().take();
    }
}

impl tabs::WindowRow {
    pub(crate) fn remove_link(&mut self, index: usize) -> Option<Rc<Linked>> {
        self.quick_tabs.remove(&index);
        let tail = self.quick_tabs.split_off(&(index + 1));
        self.quick_tabs
            .extend(tail.into_iter().map(|(i, q)| (i - 1, q)));
        let link = self.links.remove(&index);
        let tail = self.links.split_off(&(index + 1));
        self.links.extend(tail.into_iter().map(|(i, l)| (i - 1, l)));
        link
    }
    pub(crate) fn insert_link(&mut self, index: usize, link: Option<Rc<Linked>>) {
        let tail = self.quick_tabs.split_off(&index);
        self.quick_tabs
            .extend(tail.into_iter().map(|(i, q)| (i + 1, q)));
        let tail = self.links.split_off(&index);
        self.links.extend(tail.into_iter().map(|(i, l)| (i + 1, l)));
        if let Some(link) = link {
            self.links.insert(index, link);
        }
    }
}

impl Desk {
    pub(crate) fn has_link_serial(&self, serial: u64) -> bool {
        self.window_rows
            .values()
            .chain(self.main_links.iter())
            .chain(self.grid.branches.iter().map(|(_, p)| &p.branch_links))
            .any(|row| row.links.values().any(|l| l.visit_id == serial))
    }

    pub(crate) fn link_source(&self, id: EntityId) -> Option<&Tab> {
        self.linked_sources
            .get(&id)
            .or_else(|| self.tabs.iter().find(|t| t.e.entity_id() == id))
    }

    // Only clean tabs closed by a normal close command are eligible. Parked
    // editors never participate in autosave or note writes. Their last
    // known bytes may need a recovery draft after an external change.
    pub(crate) fn retain_linked_source(&mut self, mut tab: Tab, cx: &App) {
        let id = tab.e.entity_id();
        if !self.has_linked_view(id)
            || tab.opening
            || tab.conflict.is_some()
            || tab.draft.is_some()
            || tab.e.read(cx).is_composing()
            || tab.e.read(cx).value().as_ref() != tab.n.text
        {
            return;
        }
        tab.clear_popout();
        tab.footer = None;
        tab.window_selection = None;
        self.linked_sources.insert(id, tab);
    }

    pub(crate) fn transfer_linked_views(
        &mut self,
        before: &Tab,
        target: EntityId,
        path: &str,
        cx: &App,
    ) {
        for row in self
            .main_links
            .iter_mut()
            .chain(self.window_rows.values_mut())
            .chain(
                self.grid
                    .branches
                    .iter_mut()
                    .map(|(_, p)| &mut p.branch_links),
            )
        {
            for link in row
                .links
                .values_mut()
                .filter(|l| l.source == before.e.entity_id())
            {
                *link = link.transfer_writer(before, target, path, cx);
            }
        }
    }

    fn has_linked_view(&self, id: EntityId) -> bool {
        self.window_rows
            .values()
            .chain(self.main_links.iter())
            .chain(self.grid.branches.iter().map(|(_, p)| &p.branch_links))
            .any(|row| row.links.values().any(|l| l.source == id))
    }

    pub(crate) fn prune_linked_sources(&mut self) {
        // A deletion can precede the next idle probe. Schedule a final
        // revision check instead of discarding the only remaining buffer.
        for (&id, tab) in &self.linked_sources {
            if tab.conflict.is_none() && !self.has_linked_view(id) {
                self.sweep.pending.insert(id);
            }
        }
    }

    pub(crate) fn release_checked_source(&mut self, id: EntityId) {
        if self
            .linked_sources
            .get(&id)
            .is_some_and(|tab| tab.conflict.is_none() && tab.draft.is_none() && !tab.opening)
            && !self.sweep.pending.contains(&id)
            && !self.has_linked_view(id)
        {
            self.linked_sources.remove(&id);
        }
    }

    pub(crate) fn resume_note_tab(
        &mut self,
        n: Note,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Tab {
        let parked = self
            .linked_sources
            .iter()
            .find(|(_, t)| t.n.path == n.path)
            .map(|(&id, _)| id);
        if let Some(id) = parked
            && let Some(mut tab) = self.linked_sources.remove(&id)
        {
            // The caller has just read this path through Vault. Never write the
            // parked snapshot back if the disk changed while the view was open.
            if let Err(message) = tab.install_observed(&self.v, n, w, cx) {
                tab.protect_external_conflict(&self.v, message, cx);
            }
            tab.reading = false;
            return tab;
        }
        self.tab(n, w, cx)
    }

    pub(crate) fn reconnect_link(
        &mut self,
        link: &Rc<Linked>,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<Rc<Linked>> {
        let duplicate = self.has_link_serial(link.visit_id);
        if !duplicate && self.link_source(link.source).is_some() {
            return Ok(link.clone());
        }
        // A closed-tab entry holds a path and viewport only. Resolve it afresh
        // after the last open view released the original editor.
        let saved = link.saved.borrow().clone();
        let path = saved
            .as_ref()
            .map_or(link.path.as_str(), |v| v.path.as_str());
        let source = if let Some(t) = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == path)
        {
            t.e.entity_id()
        } else {
            let note = self.read_note_for_tab(path)?;
            let mut tab = self.tab(note, main, cx);
            tab.live_override = saved.as_ref().and_then(|v| v.live_override);
            let id = tab.e.entity_id();
            self.linked_sources.insert(id, tab);
            id
        };
        Ok(Rc::new(Linked {
            visit_id: if duplicate {
                Linked::serial(None)
            } else {
                link.visit_id
            },
            pinned: link.pinned.get().into(),
            source,
            path: path.to_owned(),
            mirror: Default::default(),
            baseline: Default::default(),
            saved: RefCell::new(saved),
        }))
    }

    pub(crate) fn snapshot_mirrors(
        &self,
        window: WindowId,
        cx: &App,
    ) -> std::collections::BTreeMap<usize, vault::Visit> {
        let Some(row) = self.window_rows.get(&window) else {
            return Default::default();
        };
        let count = self.window_blanks.get(&window).map_or(0, Vec::len);
        row.links
            .range(..count)
            .filter_map(|(&index, link)| {
                let tab = self.link_source(link.source)?;
                Some((index, link.snapshot(tab, cx)))
            })
            .collect()
    }

    pub(crate) fn restore_mirrors(
        &self,
        saved: std::collections::BTreeMap<usize, vault::Visit>,
        count: usize,
    ) -> std::collections::BTreeMap<usize, Rc<Linked>> {
        saved
            .into_iter()
            .filter_map(|(index, visit)| {
                if index >= count {
                    return None;
                }
                // Bind to the newly opened canonical editor, never to an old entity ID.
                let t = self
                    .tabs
                    .iter()
                    .chain(self.linked_sources.values())
                    .find(|t| t.n.path == visit.path())?;
                let (serial, position) = match visit {
                    vault::Visit::At(view) => (None, Some(*view)),
                    vault::Visit::Linked { linked, view } => (Some(linked), Some(*view)),
                    vault::Visit::Path(_) => (None, None),
                };
                let pinned = position.as_ref().is_some_and(|v| v.pinned);
                Some((
                    index,
                    Rc::new(Linked {
                        visit_id: Linked::serial(serial),
                        pinned: pinned.into(),
                        source: t.e.entity_id(),
                        path: t.n.path.clone(),
                        mirror: Default::default(),
                        baseline: Default::default(),
                        saved: RefCell::new(position),
                    }),
                ))
            })
            .collect()
    }

    pub(crate) fn linked_tab(&self, h: AnyWindowHandle, index: usize) -> Option<Rc<Linked>> {
        self.window_rows
            .get(&h.window_id())?
            .links
            .get(&index)
            .cloned()
    }
    pub(crate) fn duplicate_view(
        &self,
        source: EntityId,
        from: Option<&Linked>,
        cx: &App,
    ) -> Option<vault::View> {
        if self.review.is_some() || self.move_progress.is_some() {
            return None;
        }
        let t = self.link_source(source).filter(|t| !t.opening)?;
        let writer = t.e.read(cx);
        if writer.is_composing() {
            return None;
        }
        let Ok(revision) = self.v.buffer_revision(&t.n, &writer.value()) else {
            return None;
        };
        let mut view = if let Some(link) = from {
            if link.source != source {
                return None;
            }
            if let Some(mirror) = link.mirror.borrow().as_ref() {
                let mut v = mirror.capture(t, cx);
                groups::track_ranges(&mut v, mirror.editor.read(cx).text(), writer.text());
                v
            } else if let Some(before) = link.baseline.borrow().as_ref() {
                let mut saved = link.saved.borrow().clone()?;
                groups::track_ranges(&mut saved, before, writer.text());
                saved
            } else if let Some(saved) = link
                .saved
                .borrow()
                .as_ref()
                .filter(|v| v.revision == revision)
            {
                saved.clone()
            } else {
                let mut v = t.capture(&t.e, cx);
                v.editor_folds = None;
                v.table_anchor_right = None;
                v.selections = vec![(0, 0, false)];
                v.scroll = (0, 0);
                v.set_text_anchor(None);
                v
            }
        } else {
            t.capture(&t.e, cx)
        };
        view.revision = revision;
        view.path = t.n.path.clone();
        view.pinned = false;
        view.reading = Some(false);
        view.reading_y = 0;
        view.reading_folds = None;
        view.reading_anchor = None;
        Some(view)
    }
    pub(crate) fn open_linked_window(
        &mut self,
        source: EntityId,
        from: Option<&Linked>,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.duplicate_view(source, from, cx) else {
            return;
        };
        self.open_visit_window(vault::Visit::At(Box::new(view)), main, cx);
    }

    pub(crate) fn open_visit_window(
        &mut self,
        visit: vault::Visit,
        main: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layout = WindowLayout {
            require_link: true,
            blanks: vec![true],
            mirrors: [(0, visit)].into(),
            ..Default::default()
        };
        self.detach_group(vec![], None, layout, main, cx);
    }

    pub(super) fn duplicate_in_window(
        &mut self,
        h: AnyWindowHandle,
        source: EntityId,
        from: Option<&Linked>,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.duplicate_view(source, from, cx) else {
            return;
        };
        let _ = self.append_duplicate_view(h, source, view, cx);
    }

    pub(crate) fn append_duplicate_view(
        &mut self,
        h: AnyWindowHandle,
        source: EntityId,
        view: vault::View,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let t = self.link_source(source).ok_or("Linked source closed")?;
        let link = Rc::new(Linked {
            visit_id: Linked::serial(None),
            pinned: false.into(),
            source,
            path: view.path.clone(),
            mirror: Default::default(),
            saved: RefCell::new(Some(view)),
            baseline: RefCell::new(Some(t.e.read(cx).text().clone())),
        });
        self.append_linked_tab(h, link, cx);
        Ok(())
    }

    pub(super) fn open_linked_tab(
        &mut self,
        h: AnyWindowHandle,
        source: EntityId,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.link_source(source).filter(|t| !t.opening) else {
            return;
        };
        let path = t.n.path.clone();
        let link = Rc::new(Linked {
            visit_id: Linked::serial(None),
            pinned: false.into(),
            source,
            path: path.clone(),
            mirror: Default::default(),
            baseline: Default::default(),
            saved: Default::default(),
        });
        self.append_linked_tab(h, link, cx);
    }

    pub(super) fn append_linked_tab(
        &mut self,
        h: AnyWindowHandle,
        link: Rc<Linked>,
        cx: &mut Context<Self>,
    ) {
        let path = link.path(self).to_owned();
        let blanks = self.window_blanks.entry(h.window_id()).or_default();
        blanks.fill(false);
        let index = blanks.len();
        blanks.push(true);
        self.window_rows
            .entry(h.window_id())
            .or_default()
            .links
            .insert(index, link);
        self.visit_document(&path);
        cx.notify();
    }
}

impl Popout {
    pub(super) fn duplicate_window(
        &self,
        target: palette::Target,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.blank.input.read(cx).is_composing() {
            return;
        }
        let h = w.window_handle();
        let _ = self.owner.update(cx, |_, main, cx| {
            let _ = self.desk.update(cx, |d, cx| {
                if !d.has_window(h) {
                    return;
                }
                match target {
                    palette::Target::Editor(id)
                        if d.window_tabs(h).iter().any(|t| t.e.entity_id() == id) =>
                    {
                        d.open_linked_window(id, None, main, cx)
                    }
                    palette::Target::Blank(i) => {
                        if let Some(link) = d.linked_tab(h, i) {
                            d.open_linked_window(link.source, Some(&link), main, cx);
                        }
                    }
                    _ => {}
                }
            });
        });
    }

    pub(super) fn pin_link(
        &self,
        index: usize,
        expected: Option<&Rc<Linked>>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.desk.update(cx, |d, cx| {
            if d.move_progress.is_some() {
                return;
            }
            let Some(link) = d.linked_tab(w.window_handle(), index) else {
                return;
            };
            if expected.is_some_and(|old| !Rc::ptr_eq(old, &link)) {
                return;
            }
            link.pinned.set(!link.pinned.get());
            cx.notify();
        });
    }

    pub(super) fn sync_linked(
        &mut self,
        link: Option<&Rc<Linked>>,
        parent: &Entity<Desk>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<EditorState>> {
        let Some(link) = link else {
            self.link_focus = None;
            return None;
        };
        let d = parent.read(cx);
        let input = link.prepare(d, cx)?;
        let previous = link.editor().map(|editor| editor.read(cx).text().clone());
        let editor = link.sync_editor(input, w, cx);
        if previous.as_ref().is_none_or(|old| {
            !ropey::extra::esoterica::ropes_are_instances(old, editor.read(cx).text())
        }) {
            cx.notify();
            cx.defer({
                let owner = parent.downgrade();
                move |cx| {
                    if let Some(parent) = owner.upgrade() {
                        cx.notify(parent.entity_id());
                    }
                }
            });
        }
        let id = editor.entity_id();
        if self.blank.quick.is_none()
            && self.palette.is_none()
            && self.link_choice.is_none()
            && self.picture.is_none()
            && self.link_focus != Some(id)
        {
            editor.update(cx, |e, cx| e.focus(w, cx));
            self.link_focus = Some(id);
        }
        Some(editor)
    }

    pub(super) fn jump_to_writer(
        &mut self,
        source: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let Some((path, window)) = self
            .desk
            .read_with(cx, |d, _| {
                d.link_source(source).map(|t| (t.n.path.clone(), t.popout))
            })
            .ok()
            .flatten()
        else {
            return;
        };
        if window == Some(h) {
            self.select(source, w, cx);
            return;
        }
        let _ = self.owner.update(cx, |_, main, cx| {
            let _ = self.desk.update(cx, |d, cx| {
                if let Some(window) = window {
                    d.select_window(window, source, cx);
                } else if d.picker.is_none() && d.review.is_none() && d.move_progress.is_none() {
                    d.action(Cmd::Open(path), main, cx);
                    main.activate_window();
                }
            });
        });
    }

    pub(crate) fn follow_property(
        &mut self,
        jump: &crate::properties::mirror::Jump,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let h = w.window_handle();
        if self.palette.is_some() || self.link_choice.is_some() || self.field_sheet.is_some() {
            return false;
        }
        let Ok(Some(cmd)) = self.desk.read_with(cx, |d, cx| {
            if let Some(i) = self.blank.active {
                if !d.window_blanks.get(&h.window_id())?.get(i).copied()? {
                    return None;
                }
                let link = d.linked_tab(h, i)?;
                return jump.linked(d, &link, cx);
            }
            let tab = d.window_tab(h)?;
            jump.command(d, tab, &tab.e, cx)
        }) else {
            return false;
        };
        if matches!(cmd, Cmd::Property(..)) {
            let Some(index) = self.blank.active else {
                if self.pending_property.is_some()
                    || self.search.input.read(cx).is_composing()
                    || jump.check_movement().is_err()
                {
                    return false;
                }
                self.resume_linked_property(jump.clone(), w, cx);
                return self.field_sheet.is_some();
            };
            if self.pending_property.is_some()
                || !self.can_transfer(cx)
                || self.search.input.read(cx).is_composing()
            {
                return false;
            }
            if let Err(message) = jump.check_movement() {
                self.format_error = Some(message);
                cx.notify();
                return false;
            }
            self.edit_linked(index, w, cx);
            if self.format_error.is_some() {
                return false;
            }
            // The new tab ID and active blank are synchronized during render.
            self.pending_property = Some(jump.clone());
            cx.notify();
            return true;
        }
        if let Cmd::SearchProperty(query) = cmd {
            return self.try_property_or_tag_search("", false, Some(query), w, cx);
        }
        self.route_link(cmd, w, cx);
        true
    }

    pub(super) fn linked_body(
        &self,
        note_width: gpui::Length,
        link: &Rc<Linked>,
        editor: Option<&Entity<EditorState>>,
        h: AnyWindowHandle,
        d: &Desk,
        cx: &Context<Self>,
    ) -> Div {
        let lang = d.appearance.language;
        let mut body = div().flex().flex_col().flex_1().min_h_0().min_w_0();
        let Some(editor) = editor else {
            return body.p_4().child(lang.text(
                "Исходная вкладка закрыта. Откройте заметку заново через быстрый переход.",
                "Source tab closed. Reopen the note with Quick switcher.",
            ));
        };
        let breadcrumb = d.link_source(link.source).map(|tab| {
            note_path::NotePath::detached(
                d,
                self.desk.clone(),
                self.owner,
                h,
                tab,
                Some(link.visit_id),
            )
        });
        let mirror_id = editor.entity_id();
        let expected = Rc::downgrade(link);
        let pin = if link.pinned.get() {
            lang.text("Открепить вкладку", "Unpin tab")
        } else {
            lang.text("Закрепить вкладку", "Pin tab")
        };
        let edit_here = lang.text("Редактировать здесь", "Edit here");
        let label = hotkeys::Command::lookup(&Cmd::Read)
            .map(|cmd| {
                cmd.view_label(
                    &d.workspace,
                    lang,
                    hotkeys::CommandView::linked(link.pinned.get()),
                )
            })
            .unwrap_or_else(|| edit_here.into());
        body = body.child(
            div()
                .flex()
                .items_center()
                .min_w_0()
                .flex_none()
                .h(px(36.))
                .mb_2()
                .when(d.workspace.header, |row| {
                    d.file_bar(row)
                        .child(self.travel_button(true, d, cx))
                        .child(self.travel_button(false, d, cx))
                        .when_some(breadcrumb, |row, path| row.child(path.trail()))
                })
                .when(!d.workspace.header, |row| row.child(div().flex_1()))
                .when(d.linked_sources.contains_key(&link.source), |row| {
                    row.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(d.muted_text())
                            .child(lang.text(
                                "Сохранённая версия · редактор закрыт",
                                "Saved version · editor closed",
                            )),
                    )
                })
                .child(
                    d.link_tool("edit-linked-here", Icon::New, edit_here, label)
                        .on_click(cx.listener(move |p, _, w, cx| {
                            if p.link_focus == Some(mirror_id)
                                && let Some(i) = p.blank.active
                            {
                                p.edit_linked(i, w, cx);
                            }
                        })),
                )
                .child(
                    d.link_tool("pin-linked-here", Icon::PinView, pin, pin.into())
                        .when(link.pinned.get(), |button| button.bg(d.panel_active()))
                        .on_click(cx.listener(move |p, _, w, cx| {
                            if p.link_focus == Some(mirror_id)
                                && let Some(i) = p.blank.active
                                && let Some(link) = expected.upgrade()
                            {
                                p.pin_link(i, Some(&link), w, cx);
                            }
                        })),
                ),
        );
        if let Some(index) = self.blank.active {
            let slot = SlotIdentity::detached(d, h, index);
            if let Some(row) = d.linked_warning(link, |button, target| {
                button.on_click(cx.listener(move |p, _, w, cx| {
                    cx.stop_propagation();
                    if p.link_focus == Some(mirror_id) && p.blank.active == Some(index) {
                        p.compare_linked(&target, index, &slot, w, cx);
                    }
                }))
            }) {
                body = body.child(row);
            }
        }
        let mirror = editor.clone();
        body.child(
            self.pane_width
                .measure(crate::note_path::linked_body(&d.appearance), d)
                .child(
                    link.editor_container(
                        self.desk.clone(),
                        cx.listener(move |p, command, w, cx| {
                            if p.link_focus != Some(mirror_id) {
                                return;
                            }
                            let Some(i) = p.blank.active else { return };
                            let h = w.window_handle();
                            let result = p.desk.update(cx, |d, cx| {
                                let link = d.linked_tab(h, i).ok_or("Linked tab closed")?;
                                let jump = d.mirror_card_command(&link, command, cx)?;
                                Ok::<_, &'static str>((link, jump))
                            });
                            match result {
                                Ok(Ok((link, Some(jump)))) => {
                                    p.mirror_card_jump(&link, jump, w, cx);
                                }
                                Ok(Err(message)) => {
                                    p.format_error = Some(message.into());
                                    cx.notify();
                                }
                                _ => {}
                            }
                        }),
                    )
                    .size_full()
                    .on_mouse_move(cx.listener(move |p, ev: &MouseMoveEvent, w, cx| {
                        let Some(i) = p.blank.active else { return };
                        let h = w.window_handle();
                        let _ = p.desk.update(cx, |d, cx| {
                            if let Some(link) = d.linked_tab(h, i) {
                                d.hover_mirror_card(&link, Some(h), ev, cx);
                            }
                        });
                    }))
                    .capture_any_mouse_down(cx.listener(move |p, ev: &MouseDownEvent, w, cx| {
                        if p.link_focus != Some(mirror_id) {
                            return;
                        }
                        let Some(i) = p.blank.active else { return };
                        let h = w.window_handle();
                        if p.desk
                            .read_with(cx, |d, cx| {
                                d.linked_tab(h, i).is_some_and(|l| {
                                    l.press_marker(d, ev, cx);
                                    l.press_media(d, ev, cx)
                                        || l.press_task(d, ev, cx)
                                        || l.cards().is_some_and(|cards| cards.press(ev))
                                })
                            })
                            .unwrap_or(false)
                        {
                            cx.stop_propagation();
                            w.prevent_default();
                        }
                    }))
                    .capture_any_mouse_up(cx.listener(move |p, ev: &MouseUpEvent, w, cx| {
                        if p.link_focus != Some(mirror_id) {
                            return;
                        }
                        let Some(i) = p.blank.active else { return };
                        let h = w.window_handle();
                        if let Ok(Some(press)) = p
                            .desk
                            .read_with(cx, |d, cx| d.linked_tab(h, i)?.release_media(d, ev, cx))
                        {
                            cx.stop_propagation();
                            w.prevent_default();
                            p.activate_window_hit(mirror_id, live::WindowHit::Media(press), w, cx);
                            return;
                        }
                        if let Ok(Some(task)) = p
                            .desk
                            .read_with(cx, |d, cx| d.linked_tab(h, i)?.release_task(ev, cx))
                        {
                            cx.stop_propagation();
                            w.prevent_default();
                            p.window_mirror_task(task, w, cx);
                            return;
                        }
                        if let Ok(Some(visit)) = p
                            .desk
                            .read_with(cx, |d, cx| d.linked_tab(h, i)?.release_visual(d, ev, cx))
                        {
                            cx.stop_propagation();
                            w.prevent_default();
                            p.window_mirror_marker(visit, w, cx);
                            return;
                        }
                        let Ok(Some((link, result))) = p.desk.update(cx, |d, cx| {
                            let link = d.linked_tab(h, i)?;
                            let (page, action) = link.cards()?.release(ev)?;
                            let result = d.mirror_card_click(&link, page, action, cx);
                            Some((link, result))
                        }) else {
                            return;
                        };
                        cx.stop_propagation();
                        w.prevent_default();
                        match result {
                            Ok(Some(jump)) => {
                                p.mirror_card_jump(&link, jump, w, cx);
                            }
                            Err(message) => {
                                p.format_error = Some(message.into());
                                cx.notify();
                            }
                            _ => {}
                        }
                    }))
                    .on_action(
                        cx.listener(move |p, action: &editor_menu::PaneCommand, w, cx| {
                            let Some(i) = p.blank.active else { return };
                            if p.link_focus != Some(mirror_id)
                                || !p.can_transfer(cx)
                                || cx.has_active_drag()
                                || p.search.input.read(cx).is_composing()
                            {
                                return;
                            }
                            let h = w.window_handle();
                            let Ok(Some(id)) = p.desk.read_with(cx, |d, cx| {
                                let link = d.linked_tab(h, i)?;
                                let (_, editor) = d.linked_input(&link, cx).ok()?;
                                action
                                    .current(d, d.link_source(link.source)?, &editor, true, cx)
                                    .then_some(link.source)
                            }) else {
                                return;
                            };
                            if !p.promote_link_for_action(i, id, w, cx) {
                                return;
                            }
                            if let Ok(result) =
                                p.desk.update(cx, |d, cx| action.apply(d, true, w, cx))
                            {
                                p.format_error = result.err();
                            }
                            cx.notify();
                        }),
                    )
                    .on_action(cx.listener(move |p, action: &Correction, w, cx| {
                        p.correct_linked_word(action, w, cx);
                    }))
                    .on_action(cx.listener(move |p, action: &editor_menu::Run, w, cx| {
                        if p.link_focus != Some(mirror_id) || p.palette.is_some() {
                            return;
                        }
                        let Some(index) = p.blank.active else { return };
                        if let Some(desk) = p.desk.upgrade() {
                            let result = desk.update(cx, |d, cx| {
                                let link = d
                                    .linked_tab(w.window_handle(), index)
                                    .ok_or("Связанная вкладка закрыта")?;
                                p.run_linked_command(d, action.heading_jump(), w, cx, |w, cx| {
                                    d.run_link_menu(&link, action, w, cx)
                                })
                            });
                            p.format_error = result.err();
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |p, event: &ClickEvent, w, cx| {
                        if p.link_focus != Some(mirror_id) {
                            return;
                        }
                        if let Some(slot) = p.blank.active
                            && let Ok(Some(visit)) = p.desk.read_with(cx, |d, _| {
                                d.linked_tab(w.window_handle(), slot)?.take_marker(event)
                            })
                        {
                            cx.stop_propagation();
                            p.window_mirror_marker(visit, w, cx);
                            return;
                        }
                        let Some(click) = Desk::linked_click(&mirror, event, cx) else {
                            return;
                        };
                        cx.stop_propagation();
                        p.follow_mirror(crate::navigation::LinkOpen::Current, Some(click), w, cx);
                    }))
                    .when(d.workspace.readable, |b| b.max_w(note_width))
                    .when(d.appearance.font_wheel, |b| {
                        b.relative().child(crate::font_wheel::capture(
                            self.desk.clone(),
                            Some(self.owner),
                        ))
                    })
                    .child(
                        Editor::new(editor)
                            .context_menu(editor_menu::linked_menu(
                                self.desk.clone(),
                                link.source,
                                editor.downgrade(),
                                lang,
                            ))
                            .readonly(true)
                            .size_full()
                            .appearance(false)
                            .bordered(false)
                            .map(crate::fonts::note_style(d.appearance.mono))
                            .text_size(px(d.appearance.note_font() as f32))
                            .when_some(d.appearance.note_line_height(), |d, h| {
                                d.line_height(relative(h))
                            })
                            .aria_label(lang.text(
                                "Связанная заметка · только чтение",
                                "Linked note · read only",
                            )),
                    )
                    .relative()
                    .children(link.table_layer(
                        self.desk.clone(),
                        lang,
                        Some((h, cx.weak_entity())),
                    ))
                    .child(Desk::mirror_property_layer(
                        Rc::downgrade(link),
                        self.desk.clone(),
                        cx.listener(|p, jump, w, cx| {
                            p.follow_property(jump, w, cx);
                        }),
                    )),
                ),
        )
    }
}

impl Popout {
    pub(crate) fn apply_link_anchor(
        &mut self,
        request: bases::AnchorTransfer,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let bases::AnchorTransfer {
            edit,
            at,
            clear,
            token,
        } = request;
        let Some(index) = self.blank.active else {
            return false;
        };
        let window = w.window_handle();
        if !self.can_transfer(cx)
            || self.search.input.read(cx).is_composing()
            || !edit.matches_editor(self.link_focus)
            || !self
                .desk
                .read_with(cx, |d, cx| {
                    d.linked_tab(window, index).is_some_and(|link| {
                        edit.matches_editor(link.editor().map(|e| e.entity_id()))
                    }) && d
                        .prepare_anchor(at, clear, &token, window, cx)
                        .is_ok_and(|fresh| fresh == edit)
                })
                .unwrap_or(false)
        {
            self.format_error = Some("Связанная вкладка или представление базы изменились".into());
            cx.notify();
            return false;
        }
        if !self.promote_link_for_action(index, edit.writer(), w, cx) {
            return false;
        }
        self.format_error = self
            .desk
            .update(cx, |d, cx| edit.apply(d, true, w, cx))
            .unwrap_or_else(|_| Err("Главное окно недоступно".into()))
            .err();
        cx.notify();
        self.format_error.is_none()
    }

    pub(crate) fn mirror_card_jump(
        &mut self,
        link: &Rc<Linked>,
        jump: crate::preview::NoteAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(i) = self.blank.active else {
            return false;
        };
        if self.palette.is_some() || self.link_choice.is_some() || self.field_sheet.is_some() {
            return false;
        }
        let h = w.window_handle();
        if let crate::preview::NoteAction::CardTask(page, task) = jump {
            let Ok(Some(intent)) = self.desk.read_with(cx, |d, cx| {
                if !d.linked_tab(h, i).is_some_and(|l| Rc::ptr_eq(link, &l)) {
                    return None;
                }
                link.card_task_intent(d, &page, task, cx)
            }) else {
                self.format_error = Some("Обновите встроенную заметку".into());
                cx.notify();
                return false;
            };
            return self.window_mirror_task(intent, w, cx);
        }
        if let crate::preview::NoteAction::CardPicture(page, path) = jump {
            let Ok(Some((id, canvas))) = self.desk.read_with(cx, |d, cx| {
                if !d.linked_tab(h, i).is_some_and(|l| Rc::ptr_eq(link, &l)) {
                    return None;
                }
                Some((
                    d.mirror_picture_owner(link, &page, &path, cx)?,
                    d.v.is_board(&path),
                ))
            }) else {
                return false;
            };
            if canvas {
                return matches!(
                    self.desk.update(cx, |d, cx| {
                        d.preview_visit(vault::PreviewTarget::File(path, None), Some(h), w, cx)
                    }),
                    Ok(Ok(_))
                );
            }
            self.clear_preview(w, cx);
            self.install_picture(id, path, w, cx);
            return true;
        }
        let result = self.desk.update(cx, |d, cx| {
            if !d.linked_tab(h, i).is_some_and(|l| Rc::ptr_eq(link, &l)) {
                return Err("Linked tab changed");
            }
            d.mirror_card_target(link, jump, reading::source::Location::Window(h), w, cx)
        });
        match result {
            Ok(Ok(Some(cmd))) => {
                self.route_link(cmd, w, cx);
                true
            }
            Ok(Ok(None)) => true,
            Ok(Err(message)) => {
                self.format_error = Some(message.into());
                cx.notify();
                false
            }
            Err(_) => false,
        }
    }
}
