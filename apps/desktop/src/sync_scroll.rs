//! Observe actual scroll positions after layout, including scrollbar drags and
//! keyboard navigation. Never move a caret or activate a different group.
use super::*;
use gpui_component::input::Rope;
use ropey::extra::esoterica::ropes_are_instances;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
pub(super) struct State {
    last: Rc<RefCell<std::collections::HashMap<WindowId, WindowSample>>>,
    equal: Rc<RefCell<Vec<(Rope, Rope)>>>,
}

impl State {
    pub(super) fn forget(&self, id: WindowId) {
        self.last.borrow_mut().remove(&id);
        self.equal.borrow_mut().clear();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    document: EntityId,
    editor: EntityId,
    reading: bool,
}

pub(super) struct Surface {
    pub(super) document: EntityId,
    pub(super) editor: Entity<EditorState>,
    pub(super) reader: Option<reading::Viewport>,
}

struct WindowSample {
    handle: AnyWindowHandle,
    popout: Option<WeakEntity<popout::Popout>>,
    samples: Vec<Sample>,
}
struct Sample {
    key: Key,
    y: f64,
    following: bool,
    pending: Option<Rc<()>>,
}

#[derive(Clone, Copy)]
enum Anchor {
    Text((usize, u16)),
    Block((usize, u16)),
}

impl Surface {
    /// Carry the last painted reading position back to the same editor.
    /// The reader and editor clip different units when a line wraps.
    pub(crate) fn return_to_editor(
        viewport: &reading::Viewport,
        editor: &Entity<EditorState>,
        cx: &mut App,
    ) {
        let state = editor.read(cx);
        if state.is_composing() {
            return;
        }
        let Some(source) = viewport.painted_source() else {
            return;
        };
        if !ropes_are_instances(&source, state.text()) && &source != state.text() {
            return;
        }
        let target = Self {
            document: editor.entity_id(),
            editor: editor.clone(),
            reader: None,
        };
        if let Some(position) = viewport.sync_anchor() {
            target.follow(Anchor::Block(position), cx);
        }
    }

    pub(super) fn linked(link: &popout::linked::Linked) -> Option<Self> {
        Some(Self {
            document: link.source,
            editor: link.editor()?,
            reader: None,
        })
    }

    fn key(&self) -> Key {
        Key {
            document: self.document,
            editor: self.editor.entity_id(),
            reading: self.reader.is_some(),
        }
    }

    fn y(&self, cx: &App) -> f64 {
        match &self.reader {
            Some(view) => f32::from(view.offset().y) as f64,
            None => self.editor.read(cx).scroll_y_f64(),
        }
    }

    fn text(&self, cx: &App) -> Option<Rope> {
        match &self.reader {
            Some(view) => view.painted_source(),
            None => Some(self.editor.read(cx).text().clone()),
        }
    }

    // Keep exact UTF-8 positions between editors whenever the top row
    // contains text. A reader or a media spacer uses a whole-line fraction.
    fn anchor(&self, cx: &App) -> Option<Anchor> {
        if let Some(view) = &self.reader {
            return view.sync_anchor().map(Anchor::Block);
        }
        let editor = self.editor.read(cx);
        editor
            .viewport_anchor()
            .map(Anchor::Text)
            .or_else(|| editor.viewport_block_anchor().map(Anchor::Block))
    }

    fn follow(&self, anchor: Anchor, cx: &mut App) -> bool {
        if let Some(view) = &self.reader {
            return matches!(anchor, Anchor::Block(position) if view.follow_anchor(position));
        }
        let state = self.editor.read(cx);
        match anchor {
            Anchor::Block(position) => {
                if state.viewport_block_anchor() == Some(position) {
                    return false;
                }
                self.editor
                    .update(cx, |editor, cx| editor.restore_block_viewport(position, cx));
            }
            Anchor::Text(position) => {
                if state.viewport_anchor() == Some(position) {
                    return false;
                }
                self.editor.update(cx, |editor, cx| {
                    editor.restore_viewport(editor.scroll_offset(), Some(position), cx);
                });
            }
        }
        true
    }
}

impl Desk {
    pub(super) fn can_sync_scroll(&self) -> bool {
        self.v.name().is_some()
            && (self.workspace.sync_scroll || self.split.is_some() || !self.popouts.is_empty())
    }

    pub(super) fn toggle_sync_scroll(&mut self, cx: &mut Context<Self>) {
        if !self.can_sync_scroll() {
            return;
        }
        if let Err(error) = self.change_sync_scroll(cx) {
            self.status = error;
            cx.notify();
        }
    }

    pub(super) fn change_sync_scroll(&mut self, cx: &mut Context<Self>) -> vault::Result<()> {
        let mut next = self.workspace.clone();
        next.sync_scroll = !next.sync_scroll;
        self.v.save_workspace(&self.workspace, &next)?;
        self.workspace = next;
        self.sync_scroll = State::default();
        self.status = if self.workspace.sync_scroll {
            "Синхронная прокрутка включена для видимых представлений одной заметки"
        } else {
            "Синхронная прокрутка отключена"
        }
        .into();
        cx.notify();
        Ok(())
    }

    fn scroll_surfaces(&self) -> Vec<Surface> {
        let mut views = Vec::new();
        if !self.workspace.sync_scroll || self.graph.is_some() || self.slides.is_some() {
            return views;
        }
        if let Some(link) = self.selected_link(false).and_then(|l| Surface::linked(l)) {
            views.push(link);
        } else if !self.special_view()
            && self.active_file_path().is_none()
            && let Some(t) = self.tabs.get(self.active).filter(|t| !t.opening)
        {
            views.push(Surface {
                document: t.e.entity_id(),
                editor: t.e.clone(),
                reader: self.preview().then(|| t.reading_scroll.clone()),
            });
        }
        if self.split.is_none() {
            return views;
        }
        let panes = self
            .split
            .iter()
            .filter(|_| self.peer_web().is_none() && self.other_file_path().is_none())
            .chain(
                self.grid
                    .branches
                    .iter()
                    .map(|(_, p)| p)
                    .filter(|p| self.row_web(&p.branch_links).is_none()),
            );
        for p in panes {
            if p.file.is_some() {
                continue;
            }
            if p.state.empty_tabs.contains(&true) {
                let target = if self.split.as_ref().is_some_and(|s| s.mirror == p.mirror) {
                    PaneTarget::Secondary
                } else {
                    PaneTarget::Branch(p.mirror.entity_id())
                };
                if let Some(link) = self.pane_link(target).and_then(|l| Surface::linked(l)) {
                    views.push(link);
                }
                continue;
            }
            if let Some(t) = self
                .tabs
                .iter()
                .find(|t| t.n.path == p.state.selected && !t.opening)
            {
                views.push(Surface {
                    document: t.e.entity_id(),
                    editor: p.mirror.clone(),
                    reader: p.state.reading.then(|| p.scroll.clone()),
                });
            }
        }
        views
    }

    pub(super) fn observe_scrolling(&self, group: Div, cx: &Context<Self>) -> Div {
        if !self.workspace.sync_scroll {
            return group;
        }
        self.observe_window_scroll(group, cx.weak_entity(), None, self.scroll_surfaces())
    }

    pub(super) fn observe_window_scroll(
        &self,
        group: Div,
        desk: WeakEntity<Desk>,
        popout: Option<WeakEntity<popout::Popout>>,
        views: Vec<Surface>,
    ) -> Div {
        if !self.workspace.sync_scroll {
            return group;
        }
        let last = self.sync_scroll.last.clone();
        let cache = self.sync_scroll.equal.clone();
        let epoch = Arc::downgrade(&self.window_epoch);
        group.on_children_prepainted(move |_, w, cx| {
            let handle = w.window_handle();
            let id = handle.window_id();
            let mut windows = last.borrow_mut();
            if views.is_empty() {
                if windows.remove(&id).is_some() {
                    cache.borrow_mut().clear();
                }
                return;
            }
            let previous = windows.entry(id).or_insert_with(|| WindowSample {
                handle,
                popout: popout.clone(),
                samples: Vec::new(),
            });
            let mut drivers = Vec::new();
            if previous
                .samples
                .iter()
                .map(|s| s.key)
                .eq(views.iter().map(Surface::key))
            {
                for (surface, old) in views.iter().zip(&previous.samples) {
                    if !old.following
                        && (old.y - surface.y(cx)).abs() >= 0.01
                        && !drivers.iter().any(|k: &Key| k.document == old.key.document)
                    {
                        drivers.push(old.key);
                    }
                }
                for (surface, sample) in views.iter().zip(&mut previous.samples) {
                    sample.y = surface.y(cx);
                    sample.following = false;
                }
            } else {
                cache.borrow_mut().clear();
                previous.samples.clear();
                previous.samples.extend(views.iter().map(|v| Sample {
                    key: v.key(),
                    y: v.y(cx),
                    following: false,
                    pending: None,
                }));
            }
            if drivers.is_empty() {
                return;
            }
            drivers.retain(|key| {
                windows.iter().any(|(window, entry)| {
                    entry
                        .samples
                        .iter()
                        .any(|s| s.key.document == key.document && (*window != id || s.key != *key))
                })
            });
            if drivers.is_empty() {
                return;
            }
            // Window callbacks may run in a different order than wheel events.
            // Only the latest measured driver of each document may move peers.
            let ticket = Rc::new(());
            for (window, entry) in windows.iter_mut() {
                for sample in &mut entry.samples {
                    if let Some(key) = drivers.iter().find(|k| k.document == sample.key.document) {
                        sample.pending =
                            (*window == id && sample.key == *key).then(|| ticket.clone());
                    }
                }
            }
            let last = last.clone();
            let desk = desk.clone();
            let epoch = epoch.clone();
            w.on_next_frame(move |w, cx| {
                let Ok(current) = desk.read_with(cx, |d, cx| {
                    if !Rc::ptr_eq(&last, &d.sync_scroll.last)
                        || !epoch.ptr_eq(&Arc::downgrade(&d.window_epoch))
                        || !d.workspace.sync_scroll
                    {
                        return None;
                    }
                    let windows = last.borrow();
                    let mut visible = Vec::new();
                    for (&window, entry) in windows.iter() {
                        let views = match &entry.popout {
                            Some(p) => p
                                .read_with(cx, |p, cx| p.scroll_surface(d, entry.handle, cx))
                                .ok()
                                .flatten()
                                .into_iter()
                                .collect(),
                            None => d.scroll_surfaces(),
                        };
                        if !views
                            .iter()
                            .map(Surface::key)
                            .eq(entry.samples.iter().map(|s| s.key))
                        {
                            continue;
                        }
                        visible.push((window, views));
                    }
                    Some((visible, d.sync_scroll.equal.clone()))
                }) else {
                    return;
                };
                let Some((current, equal)) = current else {
                    return;
                };
                let Some((_, origin)) = current.iter().find(|(window, _)| *window == id) else {
                    return;
                };
                let mut refresh = Vec::new();
                let mut windows = last.borrow_mut();
                for key in drivers {
                    let Some(source) = origin.iter().find(|s| s.key() == key) else {
                        continue;
                    };
                    let Some(sample) = windows
                        .get_mut(&id)
                        .and_then(|entry| entry.samples.iter_mut().find(|s| s.key == key))
                    else {
                        continue;
                    };
                    if !sample
                        .pending
                        .as_ref()
                        .is_some_and(|t| Rc::ptr_eq(t, &ticket))
                    {
                        continue;
                    }
                    sample.pending = None;
                    if sample.y != source.y(cx) || source.editor.read(cx).is_composing() {
                        continue;
                    }
                    let Some(anchor) = source.anchor(cx) else {
                        continue;
                    };
                    let Some(text) = source.text(cx) else {
                        continue;
                    };
                    for (window, views) in &current {
                        let Some(entry) = windows.get_mut(window) else {
                            continue;
                        };
                        for (target, sample) in views.iter().zip(entry.samples.iter_mut()) {
                            if target.document != key.document
                                || (*window == id && sample.key == key)
                                || target.y(cx) != sample.y
                                || target.editor.read(cx).is_composing()
                            {
                                continue;
                            }
                            let Some(other) = target.text(cx) else {
                                continue;
                            };
                            if !same_text(&equal, &text, &other) {
                                continue;
                            }
                            let position = if target.reader.is_some() && source.reader.is_none() {
                                let Some(block) = source.editor.read(cx).viewport_block_anchor()
                                else {
                                    continue;
                                };
                                Anchor::Block(block)
                            } else {
                                anchor
                            };
                            if target.follow(position, cx) {
                                sample.following = true;
                                if !refresh.contains(&entry.handle) {
                                    refresh.push(entry.handle);
                                }
                            }
                        }
                    }
                }
                drop(windows);
                for handle in refresh {
                    if handle.window_id() == id {
                        w.refresh();
                    } else {
                        let _ = handle.update(cx, |_, window, _| window.refresh());
                    }
                }
            });
        })
    }
}

// Mirrors start as separate ropes. Avoid scanning the whole note on every tick.
fn same_text(cache: &RefCell<Vec<(Rope, Rope)>>, text: &Rope, other: &Rope) -> bool {
    if ropes_are_instances(text, other) {
        return true;
    }
    let mut cache = cache.borrow_mut();
    if cache.iter().any(|(a, b)| {
        (ropes_are_instances(a, text) && ropes_are_instances(b, other))
            || (ropes_are_instances(b, text) && ropes_are_instances(a, other))
    }) {
        return true;
    }
    if text != other {
        return false;
    }
    if cache.len() >= 6 {
        cache.remove(0);
    }
    cache.push((text.clone(), other.clone()));
    true
}
