use super::*;
mod editing;
use std::{cell::RefCell, rc::Rc};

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
    editor: Entity<EditorState>,
    _subscription: Subscription,
}

pub(crate) struct MirrorInput {
    source: Entity<EditorState>,
    restore: Option<vault::View>,
    numbers: bool,
    wrap: bool,
    tab_size: gpui_component::input::TabSize,
}

impl Linked {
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
        let numbers = d.workspace.numbers;
        let wrap = d.workspace.wrap;
        let tab_size = settings::tab_size(&d.workspace);
        Some(MirrorInput {
            source,
            restore,
            numbers,
            wrap,
            tab_size,
        })
    }
    pub(crate) fn sync_editor<T: 'static>(
        &self,
        input: MirrorInput,
        w: &mut Window,
        cx: &mut Context<T>,
    ) -> Entity<EditorState> {
        let MirrorInput {
            source,
            restore,
            numbers,
            wrap,
            tab_size,
        } = input;
        let link = self;
        let mut slot = link.mirror.borrow_mut();
        let mirror = slot.get_or_insert_with(|| {
            let text = source.read(cx).committed_text().to_string();
            let editor = cx.new(|cx| {
                EditorState::new(w, cx)
                    .language("markdown")
                    .line_number(numbers)
                    .soft_wrap(wrap)
                    .tab_size(tab_size)
                    .searchable(true)
                    .replaceable(false)
                    .default_value(text)
            });
            if let Some(view) = restore {
                groups::restore_editor(&editor, &view, cx);
            }
            let subscription = cx.observe(&source, |_, _, cx| cx.notify());
            Mirror {
                editor,
                _subscription: subscription,
            }
        });
        let editor = mirror.editor.clone();
        if source.read(cx).committed_text() != editor.read(cx).text() {
            let text = source.read(cx).committed_text().to_string();
            let old = editor.read(cx).value();
            editor.update(cx, |e, cx| reload::replace(e, &old, &text, w, cx));
        }
        editor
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
            view.selections = vec![(0, 0, false)];
            view.scroll = (0, 0);
            view.scroll_anchor = None;
            view.pinned = self.pinned.get();
            view.reading = Some(false);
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
            let mut view = tab.capture(&mirror.editor, cx);
            // A hidden mirror can lag behind the saved source. Remap its ranges
            // against the same snapshot used for the canonical tab.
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
        view.pinned = self.pinned.get();
        view.reading = Some(false);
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
            let mut view = t.capture(&mirror.editor, cx);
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
        view.reading_anchor = None;
        view.reading_y = 0;
        view.pinned = self.pinned.get();
        view.revision = revision;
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
    // editors never participate in checkpoints, autosave, or file writes.
    pub(crate) fn retain_linked_source(&mut self, mut tab: Tab, cx: &App) {
        let id = tab.e.entity_id();
        if !self
            .window_rows
            .values()
            .chain(self.main_links.iter())
            .chain(self.grid.branches.iter().map(|(_, p)| &p.branch_links))
            .any(|row| row.links.values().any(|l| l.source == id))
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

    pub(crate) fn prune_linked_sources(&mut self) {
        self.linked_sources.retain(|id, _| {
            self.window_rows
                .values()
                .chain(self.main_links.iter())
                .chain(self.grid.branches.iter().map(|(_, p)| &p.branch_links))
                .any(|row| row.links.values().any(|l| l.source == *id))
        });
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
            if let Err(message) = tab.install_external(n, w, cx) {
                tab.conflict = Some(message);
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
            let note = self.v.read(path)?;
            let tab = self.tab(note, main, cx);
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

    pub(super) fn linked_tab(&self, h: AnyWindowHandle, index: usize) -> Option<Rc<Linked>> {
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
        let Some(t) = self.link_source(source).filter(|t| !t.opening) else {
            return None;
        };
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
                let mut v = t.capture(&mirror.editor, cx);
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
                v.selections = vec![(0, 0, false)];
                v.scroll = (0, 0);
                v.scroll_anchor = None;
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
        let layout = WindowLayout {
            require_link: true,
            blanks: vec![true],
            mirrors: [(0, vault::Visit::At(Box::new(view)))].into(),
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
        let Some(t) = self.link_source(source) else {
            return;
        };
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
        let editor = link.sync_editor(input, w, cx);
        let id = editor.entity_id();
        if self.blank.quick.is_none()
            && self.palette.is_none()
            && self.link_choice.is_none()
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

    pub(super) fn linked_body(
        &self,
        link: &Linked,
        editor: Option<&Entity<EditorState>>,
        h: AnyWindowHandle,
        d: &Desk,
        cx: &Context<Self>,
    ) -> Div {
        let mut body = div().flex().flex_col().flex_1().min_h_0().min_w_0();
        let Some(editor) = editor else {
            return body
                .p_4()
                .child("Исходная вкладка закрыта. Откройте заметку заново через быстрый переход.");
        };
        let hover = d.selected();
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
        let label = hotkeys::Command::lookup(&Cmd::Read)
            .map(|cmd| cmd.label(&d.workspace))
            .unwrap_or_default();
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .when(d.workspace.header, |row| {
                    row.child(self.travel_button(true, d, cx))
                        .child(self.travel_button(false, d, cx))
                        .when_some(breadcrumb, |row, path| row.child(path.trail()))
                })
                .when(!d.workspace.header, |row| row.child(div().flex_1()))
                .when(d.linked_sources.contains_key(&link.source), |row| {
                    row.child(
                        div()
                            .text_xs()
                            .text_color(d.accent())
                            .child("Сохранённая версия · редактор закрыт"),
                    )
                })
                .child(
                    div()
                        .id("edit-linked-here")
                        .role(Role::Button)
                        .aria_label("Редактировать здесь")
                        .flex_none()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .text_color(d.accent())
                        .hover(move |b| b.bg(hover))
                        .child("Редактировать здесь")
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(move |p, _, w, cx| {
                            if p.link_focus == Some(mirror_id)
                                && let Some(i) = p.blank.active
                            {
                                p.edit_linked(i, w, cx);
                            }
                        })),
                )
                .when_some(
                    d.link_source(link.source).and_then(|t| t.conflict.as_ref()),
                    |r, message| {
                        r.child(
                            div()
                                .text_xs()
                                .text_color(d.accent())
                                .child(message.clone()),
                        )
                    },
                ),
        );
        let mirror = editor.clone();
        body.child(
            div()
                .flex_1()
                .min_h_0()
                .px_3()
                .flex()
                .justify_center()
                .child(
                    div()
                        .size_full()
                        .id("window-linked-body")
                        .on_click(cx.listener(move |p, event: &ClickEvent, w, cx| {
                            if p.link_focus != Some(mirror_id) {
                                return;
                            }
                            let Some(click) = Desk::linked_click(&mirror, event, cx) else {
                                return;
                            };
                            cx.stop_propagation();
                            p.follow_mirror(false, Some(click), w, cx);
                        }))
                        .when(d.workspace.readable, |b| {
                            b.max_w(px(d.workspace.readable_width() as f32))
                        })
                        .child(
                            Editor::new(editor)
                                .readonly(true)
                                .size_full()
                                .appearance(false)
                                .bordered(false)
                                .font_family(if d.appearance.mono {
                                    "Consolas"
                                } else {
                                    "Segoe UI"
                                })
                                .text_size(px(d.appearance.font as f32))
                                .aria_label("Связанная заметка · только чтение"),
                        ),
                ),
        )
    }
}
