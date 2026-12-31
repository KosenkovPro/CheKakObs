use super::*;
macro_rules! catalog_mut {
    ($desk:ident,$owner:expr,$missing:expr) => {
        match $owner {
            None => &mut $desk.sidebar.catalog,
            Some(id) => match $desk.window_mentions.get_mut(&id) {
                Some(r) => &mut r.catalog,
                None => $missing,
            },
        }
    };
}
mod batch;
mod menu;
mod navigation;
mod position;
mod windows;
use crate::sidebar::link_cursor;
fn next_epoch() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    // Distinguish stale client tokens across application launches as well as rescans.
    static NEXT: std::sync::LazyLock<AtomicU64> = std::sync::LazyLock::new(|| {
        let start = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        AtomicU64::new(start.as_nanos() as u64 ^ (u64::from(std::process::id()) << 32))
    });
    NEXT.fetch_add(1, Ordering::Relaxed)
}
use std::sync::Weak;
use vault::properties::Catalog;
const PAGE: usize = 60;
const FILES: usize = link_cursor::EXCERPTS;

#[derive(Default)]
pub(crate) struct CatalogPanel {
    pub(crate) active: bool,
    batch: Option<batch::Batch>,
    batch_owner: Option<WindowId>,
    epoch: u64,
    shared_epoch: u64,
    outcome: Option<(String, Option<vault::Result<()>>)>,
    pub(crate) input: Option<Entity<InputState>>,
    tree: Weak<Vault>,
    forms: std::cell::RefCell<Weak<()>>,
    token: Option<Arc<()>>,
    watch: Option<Arc<vault::QueryWatch>>,
    checking: bool,
    data: Option<vault::Result<Arc<Catalog>>>,
    force: bool,
    pub(crate) by_count: bool,
    pub(crate) reverse: bool,
    pub(crate) initial_query: String,
    pub(crate) parked: Option<vault::CatalogPosition>,
    indices: Vec<usize>,
    mismatches: usize,
    unused: Vec<String>,
    unused_limit: usize,
    page: usize,
    cursor: link_cursor::Cursor,
    expanded: Option<(usize, usize)>,
    scroll: ScrollHandle,
}

impl CatalogPanel {
    /// A form keeps the same inventory alive as the inspector, without
    /// opening a sidebar or taking focus away from the property name.
    pub(crate) fn keep_names(&self) -> Arc<()> {
        let mut weak = self.forms.borrow_mut();
        let lease = weak.upgrade().unwrap_or_default();
        *weak = Arc::downgrade(&lease);
        lease
    }

    pub(crate) fn names(&self, v: &Arc<Vault>) -> Option<&Arc<Catalog>> {
        if self.watch.is_none() || !self.tree.ptr_eq(&Arc::downgrade(v)) {
            return None;
        }
        self.data.as_ref()?.as_ref().ok()
    }

    pub(crate) fn name_coverage(&self, v: &Arc<Vault>) -> Option<Result<usize, ()>> {
        if self.token.is_none() || !self.tree.ptr_eq(&Arc::downgrade(v)) {
            return None;
        }
        match self.data.as_ref()? {
            Ok(data) if self.watch.is_some() => Some(Ok(data.skipped)),
            Err(_) => Some(Err(())),
            _ => None,
        }
    }

    pub(crate) fn new_type(
        &self,
        v: &Arc<Vault>,
        workspace: &vault::Workspace,
        name: &str,
    ) -> Option<Format> {
        workspace.new_property_type(name).or_else(|| {
            let keys = &self.names(v)?.keys;
            let folded = name.to_lowercase();
            let index = keys.binary_search_by(|k| k.folded.cmp(&folded)).ok()?;
            keys[index].suggested_format()
        })
    }

    // A layout change may close the panel while the vault worker is still writing.
    pub(crate) fn reset_view(&mut self) {
        let outcome = self.outcome.take();
        *self = Self {
            outcome,
            ..Default::default()
        };
    }
    pub(crate) fn ready_token(&self) -> Option<Weak<()>> {
        self.watch.as_ref()?;
        self.token.as_ref().map(Arc::downgrade)
    }
    fn writing(&self) -> bool {
        self.outcome
            .as_ref()
            .is_some_and(|(_, result)| result.is_none())
    }
    pub(crate) fn invalidate(&mut self) {
        self.token = None;
        self.watch = None;
        self.checking = false;
    }
    pub(crate) fn current(&self, id: &Weak<()>) -> bool {
        self.token
            .as_ref()
            .is_some_and(|t| id.ptr_eq(&Arc::downgrade(t)))
    }
    fn replace(
        &mut self,
        data: vault::Result<Arc<Catalog>>,
        workspace: &vault::Workspace,
        cx: &App,
    ) {
        let selected = self.anchor();
        let old_page = self.page;
        let scroll = self.scroll.clone();
        let anchor = self.expanded.and_then(|(i, start)| {
            let item = self.data.as_ref()?.as_ref().ok()?.keys.get(i)?;
            Some((item.folded.clone(), item.files.get(start)?.clone(), start))
        });
        if data.is_err() {
            self.parked = self.snapshot_position();
        }
        self.epoch = next_epoch();
        self.data = Some(data);
        self.filter(workspace, cx);
        if matches!(self.data, Some(Ok(_)))
            && let Some(position) = self.parked.take()
        {
            self.restore_position(position);
            return;
        }
        self.page = old_page.min(self.indices.len().saturating_sub(1) / PAGE * PAGE);
        if let (Some((name, path, old)), Some(Ok(data))) = (anchor, &self.data)
            && let Some(rank) = self
                .indices
                .iter()
                .position(|&i| data.keys[i].folded == name)
        {
            self.page = rank / PAGE * PAGE;
            let index = self.indices[rank];
            let files = &data.keys[index].files;
            let start = files
                .binary_search(&path)
                .unwrap_or(old.min(files.len().saturating_sub(1)));
            self.expanded = Some((index, start / FILES * FILES));
        }
        self.scroll = scroll;
        if let Some(anchor) = selected {
            self.restore_choice(anchor);
        }
    }
    pub(crate) fn resort(
        &mut self,
        (by_count, reverse): (bool, bool),
        workspace: &vault::Workspace,
        cx: &App,
    ) {
        if (by_count, reverse) == (self.by_count, self.reverse) {
            return;
        }
        let anchor = self.anchor();
        let open = self.expanded;
        self.by_count = by_count;
        self.reverse = reverse;
        self.filter(workspace, cx);
        if let Some(anchor) = anchor {
            self.restore_choice(anchor);
        }
        if let Some((id, start)) = open
            && let Some(rank) = self.indices.iter().position(|&i| i == id)
        {
            if self.cursor.selected.is_none() {
                self.select_key(rank, None);
            }
            if self.page == rank / PAGE * PAGE {
                self.expanded = Some((id, start));
            }
        }
    }
    fn filter(&mut self, workspace: &vault::Workspace, cx: &App) {
        self.scroll = ScrollHandle::new();
        self.cursor.select(None);
        self.expanded = None;
        self.page = 0;
        self.indices.clear();
        self.mismatches = 0;
        self.unused.clear();
        self.unused_limit = PAGE;
        let Some(Ok(data)) = &self.data else {
            return;
        };
        let query = self
            .input
            .as_ref()
            .map(|q| q.read(cx).value().trim().to_lowercase())
            .unwrap_or_else(|| self.initial_query.trim().to_lowercase());
        self.unused.extend(
            workspace
                .property_types
                .keys()
                .filter(|key| {
                    key.contains(&query)
                        && data
                            .keys
                            .binary_search_by(|field| field.folded.cmp(key))
                            .is_err()
                })
                .cloned(),
        );
        self.indices.extend(
            data.keys
                .iter()
                .enumerate()
                .filter(|(_, key)| key.folded.contains(&query))
                .map(|(i, _)| i),
        );
        if self.by_count {
            self.indices.sort_by(|&a, &b| {
                let order = data.keys[a].files.len().cmp(&data.keys[b].files.len());
                if self.reverse { order } else { order.reverse() }
            });
        } else if self.reverse {
            self.indices.reverse();
            self.unused.reverse();
        }
        self.count_mismatches(workspace);
    }
}

impl Desk {
    pub(crate) fn import_property_types(
        &mut self,
        preview: &vault::properties::type_import::Preview,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.workspace.properties
            || self.picker.is_some()
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.recovery_in_progress()
            || std::iter::once(&self.sidebar.catalog)
                .chain(self.window_mentions.values().map(|r| &r.catalog))
                .any(|p| p.writing() || p.batch.is_some())
        {
            return Err(self
                .appearance
                .language
                .text(
                    "Включите свойства и завершите текущую операцию.",
                    "Enable properties and finish pending operations.",
                )
                .into());
        }
        let mut next = self.workspace.clone();
        preview.apply(&mut next).map_err(|_| {
            self.appearance
                .language
                .text("Повторите просмотр типов.", "Review property types again.")
                .to_owned()
        })?;
        self.v.save_workspace(&self.workspace, &next)?;
        self.workspace = next;
        for p in std::iter::once(&mut self.sidebar.catalog)
            .chain(self.window_mentions.values_mut().map(|r| &mut r.catalog))
        {
            p.filter(&self.workspace, cx);
        }
        cx.refresh_windows();
        cx.notify();
        Ok(())
    }

    fn set_property_type(&mut self, name: &str, kind: Option<Format>, cx: &mut Context<Self>) {
        if !self.workspace.properties || self.workspace.property_type(name) == kind {
            return;
        }
        let mut next = self.workspace.clone();
        let key = name.to_lowercase();
        if let Some(format) = kind {
            next.property_types
                .insert(key.clone(), (name.to_owned(), format));
        } else {
            next.property_types.remove(&key);
        }
        match self.v.save_workspace(&self.workspace, &next) {
            Ok(()) => {
                self.workspace = next;
                for p in std::iter::once(&mut self.sidebar.catalog)
                    .chain(self.window_mentions.values_mut().map(|r| &mut r.catalog))
                {
                    p.count_mismatches(&self.workspace);
                }
                cx.refresh_windows();
                if kind.is_none() {
                    for p in std::iter::once(&mut self.sidebar.catalog)
                        .chain(self.window_mentions.values_mut().map(|r| &mut r.catalog))
                    {
                        if let Some(rank) = p.unused.iter().position(|name| name == &key) {
                            p.unused.remove(rank);
                            // Unused entries follow the indexed keys in cursor coordinates.
                            if let Some(Ok(data)) = &p.data
                                && let Some((i, _)) = p.cursor.selected
                                && i >= data.keys.len() + rank
                            {
                                p.cursor
                                    .select((i > data.keys.len() + rank).then(|| (i - 1, None)));
                            }
                        }
                    }
                }
                self.status = format!("Тип свойства «{name}» сохранён. Заметки не изменены");
            }
            Err(e) => self.status = e,
        }
        cx.notify();
    }

    fn find_catalog_key(&mut self, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        if !self.workspace.search_enabled
            || name.chars().any(char::is_control)
            || (!self.has_window(w.window_handle()) && self.q.read(cx).is_composing())
        {
            return;
        }
        let Some(query) = vault::properties::search_query(name, None) else {
            return;
        };
        if self.has_window(w.window_handle()) {
            self.defer_catalog_action(w, Some(query), None, cx);
            return;
        }
        self.search_property_query(query, w, cx);
    }

    pub(crate) fn search_property_query(
        &mut self,
        query: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.search_enabled || self.q.read(cx).is_composing() {
            return;
        }
        self.parked_query = None;
        self.search_open = true;
        self.term = query;
        self.q
            .update(cx, |q, cx| q.set_value(self.term.clone(), w, cx));
        self.bookmarks = false;
        self.left = true;
        self.offset = 0;
        self.refresh(cx);
    }

    pub(crate) fn catalog_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.sidebar.catalog.batch_owner == self.catalog_owner(w) && self.batch_key(e, w, cx) {
            return true;
        }
        let owner = self.catalog_owner(w);
        let busy = self.sidebar.catalog.writing()
            || (self.sidebar.catalog.batch.is_some() && self.sidebar.catalog.batch_owner == owner)
            || self.sidebar.catalog.watch.is_none()
            || owner.is_some_and(|id| {
                self.window_mentions
                    .get(&id)
                    .is_none_or(|r| r.catalog.shared_epoch != self.sidebar.catalog.epoch)
            });
        let p = catalog_mut!(self, owner, return false);
        let Some(input) = p
            .input
            .clone()
            .filter(|q| p.active && q.read(cx).focus_handle(cx).is_focused(w))
        else {
            return false;
        };
        if input.read(cx).is_composing() {
            return true;
        }
        let empty = input.read(cx).value().is_empty();
        let direction = link_cursor::direction(e, empty);
        let modifiers = e.keystroke.modifiers;
        let mismatch =
            e.keystroke.key == "f3" && !modifiers.alt && !modifiers.platform && !modifiers.control;
        let copy_name = e.keystroke.key == "c"
            && if cfg!(target_os = "macos") {
                modifiers.platform && !modifiers.control
            } else {
                modifiers.control && !modifiers.platform
            }
            && !modifiers.alt
            && !modifiers.shift
            && input.read(cx).selected_range().is_empty()
            && matches!(p.cursor.selected, Some((_, None)));
        if !copy_name
            && !mismatch
            && direction.is_none()
            && !matches!(e.keystroke.key.as_str(), "enter" | "escape" | "f2")
        {
            return true;
        }
        w.prevent_default();
        cx.stop_propagation();
        if cx.has_active_drag() || busy {
            return true;
        }
        if e.keystroke.key == "escape" {
            if e.is_held {
                return true;
            }
            if let Some((id, _)) = p.expanded.take() {
                p.cursor.select(Some((id, None)));
            } else if !empty {
                input.update(cx, |q, cx| q.set_value("", w, cx));
                p.filter(&self.workspace, cx);
            } else {
                p.cursor.select(None);
                self.focus_catalog_source(w, cx);
            }
            cx.notify();
            return true;
        }
        let Some(Ok(data)) = p
            .data
            .clone()
            .filter(|_| p.watch.is_some() && p.token.is_some())
        else {
            return true;
        };
        if mismatch {
            p.jump_mismatch(&data, &self.workspace, modifiers.shift);
            cx.notify();
            return true;
        }
        if let Some(direction) = direction {
            p.navigate(&data, direction);
            cx.notify();
            return true;
        }
        if e.is_held {
            return true;
        }
        let Some((i, file)) = p
            .cursor
            .selected
            .or_else(|| p.expanded.map(|(i, _)| (i, None)))
            .or_else(|| p.indices.get(p.page).map(|&i| (i, None)))
        else {
            return true;
        };
        if copy_name {
            let name = data.keys.get(i).map(|key| &key.name).or_else(|| {
                p.unused
                    .get(i.checked_sub(data.keys.len())?)
                    .and_then(|k| self.workspace.property_types.get(k))
                    .map(|(name, _)| name)
            });
            if let Some(name) = name {
                cx.write_to_clipboard(ClipboardItem::new_string(name.clone()));
                self.status = format!("Имя свойства «{name}» скопировано");
                cx.notify();
            }
            return true;
        }
        let Some(key) = data.keys.get(i) else {
            if e.keystroke.key == "enter"
                && let Some(name) = p
                    .unused
                    .get(i - data.keys.len())
                    .and_then(|k| self.workspace.property_types.get(k))
                    .map(|(n, _)| n.clone())
            {
                self.find_catalog_key(&name, w, cx);
            }
            return true;
        };
        if e.keystroke.key == "f2" {
            if data.recovery.is_none() && e.keystroke.modifiers == gpui::Modifiers::default() {
                self.begin_batch(Some(i), None, w, cx)
            }
        } else if e.keystroke.modifiers.control || e.keystroke.modifiers.platform {
            self.find_catalog_key(&key.name, w, cx);
        } else if let Some(j) = file {
            if let Some(path) = key.files.get(j)
                && self.v.contains_note(path)
                && !self.jump_busy(cx)
            {
                self.open_catalog_note(path.to_string(), w, cx);
            }
        } else {
            p.toggle(i);
            cx.notify();
        }
        true
    }

    pub(crate) fn sync_property_catalog(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let visible = self.workspace.properties
            && self.sidebar_visible()
            && self.inspector_shows(RightTab::Properties);
        let main = visible && self.sidebar.catalog.active;
        let other = self
            .window_mentions
            .values()
            .any(|r| r.shows(RightTab::Properties) && r.catalog.active);
        let panel = &mut self.sidebar.catalog;
        if panel.batch.is_some()
            && !panel.writing()
            && !panel.batch_owner.map_or(main, |id| {
                self.window_mentions
                    .get(&id)
                    .is_some_and(|r| r.shows(RightTab::Properties) && r.catalog.active)
            })
        {
            panel.batch = None;
        }
        if !self.workspace.properties {
            panel.reset_view();
            return false;
        }
        if !main && !other && panel.forms.borrow().strong_count() == 0 {
            panel.invalidate();
            panel.batch = None;
            panel.parked = panel.snapshot_position();
            panel.data = None;
            panel.indices.clear();
            panel.cursor.select(None);
            panel.expanded = None;
            return false;
        }
        if panel.writing() {
            return main;
        }
        if panel.input.is_none() && (main || other) {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(
                        self.appearance
                            .language
                            .text("Найти свойство в хранилище", "Find property in vault"),
                    )
                    .default_value(std::mem::take(&mut panel.initial_query))
            });
            cx.subscribe(
                &input,
                |s, q, ev: &gpui_component::input::InputEvent, cx| {
                    let p = &mut s.sidebar.catalog;
                    if p.input.as_ref() == Some(&q)
                        && matches!(ev, gpui_component::input::InputEvent::Change)
                    {
                        p.filter(&s.workspace, cx);
                        cx.notify();
                    }
                },
            )
            .detach();
            panel.input = Some(input);
        }
        let v = self.v.clone();
        if panel.tree.ptr_eq(&Arc::downgrade(&v)) && panel.token.is_some() {
            return main;
        }
        panel.invalidate();
        panel.tree = Arc::downgrade(&v);
        let token = Arc::new(());
        let id = Arc::downgrade(&token);
        panel.token = Some(token);
        let previous = if std::mem::take(&mut panel.force) {
            None
        } else {
            panel.data.as_ref().and_then(|r| r.as_ref().ok()).cloned()
        };
        let worker = id.clone();
        let task = cx.background_executor().spawn(async move {
            let cancelled = || worker.strong_count() == 0;
            v.property_catalog(previous.as_deref(), cancelled)
                .map(Arc::new)
        });
        cx.spawn(async move |this, cx| {
            let data = task.await;
            let _ = this.update(cx, |s, cx| {
                let p = &mut s.sidebar.catalog;
                if p.current(&id) && p.tree.ptr_eq(&Arc::downgrade(&s.v)) {
                    p.watch = data.as_ref().ok().map(|d| d.watch.clone());
                    p.token = Some(Arc::new(()));
                    p.replace(data, &s.workspace, cx);
                    cx.notify();
                }
            });
        })
        .detach();
        main
    }

    pub(crate) fn poll_property_catalog(&mut self, cx: &mut Context<Self>) {
        // Closing a detached form need not cause an immediate main-window render.
        // Cancel its worker before scheduling another vault-wide metadata check.
        if self.sidebar.catalog.token.is_some()
            && self.sidebar.catalog.forms.borrow().strong_count() == 0
            && !(self.sidebar.catalog.active
                && self.sidebar_visible()
                && self.inspector_shows(RightTab::Properties))
            && !self
                .window_mentions
                .values()
                .any(|r| r.shows(RightTab::Properties) && r.catalog.active)
        {
            self.sidebar.catalog.invalidate();
            cx.notify();
            return;
        }
        let panel = &mut self.sidebar.catalog;
        if panel.checking {
            return;
        }
        let (Some(watch), Some(token)) = (panel.watch.clone(), panel.token.as_ref()) else {
            return;
        };
        panel.checking = true;
        let id = Arc::downgrade(token);
        let worker = id.clone();
        let v = self.v.clone();
        let task = cx
            .background_executor()
            .spawn(async move { watch.changed(&v, || worker.strong_count() == 0) });
        cx.spawn(async move |this, cx| {
            let changed = task.await;
            let _ = this.update(cx, |s, cx| {
                let p = &mut s.sidebar.catalog;
                if p.current(&id) {
                    p.checking = false;
                    if changed {
                        p.invalidate();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn catalog_view(&self, cx: &Context<Self>) -> (Div, Div, ScrollHandle) {
        self.catalog_view_for(None, &self.sidebar.catalog, cx)
    }
    pub(crate) fn catalog_view_for(
        &self,
        owner: Option<WindowId>,
        p: &CatalogPanel,
        cx: &Context<Self>,
    ) -> (Div, Div, ScrollHandle) {
        let lang = self.appearance.language;
        if self.sidebar.catalog.writing() {
            return (
                div()
                    .p_2()
                    .child(lang.text("Запись изменений…", "Saving changes…")),
                div(),
                p.scroll.clone(),
            );
        }
        if self.sidebar.catalog.batch_owner == owner
            && let Some(b) = &self.sidebar.catalog.batch
        {
            return self.batch_view(b, cx);
        }
        let mut header = div().flex().flex_col().gap_1().px_2().py_1();
        let mut rows = div().flex().flex_col().gap_1();
        let scroll = p.scroll.clone();
        if let Some(q) = &p.input {
            header = header.child(Input::new(q));
        }
        let other_batch = self.sidebar.catalog.batch.is_some();
        if other_batch {
            header = header.child(div().text_xs().child(lang.text(
                "Завершите массовое изменение свойств в другом окне",
                "Finish the bulk property change in the other window",
            )));
        }
        let mut controls = div().flex().items_center().gap_2().text_sm();
        for (id, label, order) in [
            (
                "catalog-order",
                if p.by_count {
                    lang.text("По количеству", "By frequency")
                } else {
                    lang.text("По имени", "By name")
                },
                Some((!p.by_count, false)),
            ),
            (
                "catalog-direction",
                if p.by_count == p.reverse {
                    "↑"
                } else {
                    "↓"
                },
                Some((p.by_count, !p.reverse)),
            ),
            ("catalog-refresh", lang.text("Обновить", "Refresh"), None),
        ] {
            controls = controls.child(
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(if id == "catalog-direction" {
                        if p.by_count == p.reverse {
                            lang.text("Сортировать по убыванию", "Sort descending")
                        } else {
                            lang.text("Сортировать по возрастанию", "Sort ascending")
                        }
                    } else {
                        label
                    })
                    .cursor_pointer()
                    .text_color(self.accent())
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let p = catalog_mut!(s, owner, return);
                        if let Some(order) = order {
                            p.resort(order, &s.workspace, cx);
                        } else {
                            s.sidebar.catalog.force = true;
                            s.sidebar.catalog.invalidate();
                        }
                        cx.notify();
                    })),
            );
        }
        header = header.child(controls);
        if p.data.is_some()
            && self.sidebar.catalog.watch.is_none()
            && !matches!(self.sidebar.catalog.data, Some(Err(_)))
        {
            return (
                header,
                rows.child(lang.text("Обновление…", "Updating…")),
                scroll,
            );
        }
        let data = match &p.data {
            Some(Ok(data)) => data,
            Some(Err(e)) => return (header, rows.child(e.clone()), scroll),
            None => {
                return (
                    header,
                    rows.child(lang.text("Собираю свойства…", "Collecting properties…")),
                    scroll,
                );
            }
        };
        let Some(token) = &p.token else {
            return (header, rows, scroll);
        };
        header = header.child(div().text_xs().child(format!(
            "{} · {}   {} · {}",
            lang.text("Свойств", "Properties"),
            p.indices.len(),
            lang.text("Заметок", "Notes"),
            data.scanned
        )));
        if p.mismatches > 0 {
            let tint = self.selected();
            let mut line = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_xs()
                .child(format!(
                    "{} · {}",
                    lang.text("Расхождения типов", "Type mismatches"),
                    p.mismatches
                ));
            for (prev, label, key) in [
                (
                    true,
                    lang.text("Предыдущее расхождение", "Previous mismatch"),
                    "Shift+F3",
                ),
                (
                    false,
                    lang.text("Следующее расхождение", "Next mismatch"),
                    "F3",
                ),
            ] {
                let stamp = Arc::downgrade(token);
                let title = format!("{label} · {key}");
                line = line.child(
                    div()
                        .id(key)
                        .role(Role::Button)
                        .aria_label(title.clone())
                        .tab_index(0)
                        .cursor_pointer()
                        .px_1()
                        .rounded_sm()
                        .text_color(self.accent())
                        .hover(move |el| el.bg(tint))
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx)
                        })
                        .child(if prev { "↑" } else { "↓" })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if !s.sidebar.catalog.current(&stamp) {
                                return;
                            }
                            let p = catalog_mut!(s, owner, return);
                            if !p.current(&stamp)
                                || p.input.as_ref().is_some_and(|q| q.read(cx).is_composing())
                            {
                                return;
                            }
                            let Some(Ok(data)) = p.data.clone() else {
                                return;
                            };
                            if p.jump_mismatch(&data, &s.workspace, prev) {
                                if let Some(input) = &p.input {
                                    input.read(cx).focus_handle(cx).focus(w, cx);
                                }
                                cx.notify();
                            }
                        })),
                );
            }
            header = header.child(line);
        }
        if !other_batch && data.recovery.is_some() {
            let id = Arc::downgrade(token);
            header = header.child(
                div()
                    .id("recover-property-rename")
                    .role(Role::Button)
                    .cursor_pointer()
                    .text_color(self.accent())
                    .child(lang.text(
                        "Проверить незавершённое переименование",
                        "Review unfinished rename",
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.sidebar.catalog.current(&id) {
                            s.begin_batch(None, None, w, cx);
                        }
                    })),
            );
        }
        if data.skipped > 0 {
            header = header.child(div().text_xs().child(format!(
                "{} · {}",
                lang.text("Не разобрано заметок", "Unparsed notes"),
                data.skipped
            )));
        }
        if p.indices.is_empty() && p.unused.is_empty() {
            rows = rows.child(lang.text("Свойства не найдены", "No properties found"));
        }
        if p.page == 0 && !p.unused.is_empty() {
            rows = rows.child(div().text_xs().child(format!(
                "{} · {}",
                lang.text(
                    "Настроены, но не найдены в индексе",
                    "Configured but missing from the index"
                ),
                p.unused.len()
            )));
            for (i, key) in p.unused.iter().take(p.unused_limit).enumerate() {
                let Some((name, kind)) = self.workspace.property_types.get(key) else {
                    continue;
                };
                let name = name.clone();
                let id = Arc::downgrade(token);
                rows = rows.child(
                    p.cursor.row(
                        div()
                            .flex()
                            .items_center()
                            .min_w_0()
                            .gap_1()
                            .child(self.glyph(property_icon(&name, Some(*kind)), 15.))
                            .child({
                                let label = format!(
                                    "{name} · {}",
                                    type_label(*kind, self.appearance.language)
                                );
                                let mut row = div()
                                    .id(("catalog-unused", i))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .child(name.clone())
                                    .tooltip(move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(label.clone())
                                            .build(w, cx)
                                    });
                                if self.workspace.search_enabled
                                    && !name.chars().any(char::is_control)
                                {
                                    let stamp = id.clone();
                                    let property = name.clone();
                                    row = row
                                        .role(Role::Button)
                                        .aria_label(format!(
                                            "{} «{name}»",
                                            lang.text("Искать по свойству", "Search for property")
                                        ))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |d, _, w, cx| {
                                            if d.sidebar.catalog.current(&stamp) {
                                                d.find_catalog_key(&property, w, cx);
                                            }
                                        }));
                                }
                                self.catalog_menu(
                                    row,
                                    owner,
                                    None,
                                    name.clone(),
                                    id.clone(),
                                    false,
                                    cx,
                                )
                            })
                            .child(
                                div()
                                    .id(("catalog-forget", i))
                                    .aria_label(format!(
                                        "{} «{name}»",
                                        lang.text(
                                            "Сбросить тип свойства",
                                            "Reset type for property"
                                        )
                                    ))
                                    .role(Role::Button)
                                    .text_sm()
                                    .text_color(self.accent())
                                    .cursor_pointer()
                                    .child(lang.text("Сбросить тип", "Reset type"))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if s.sidebar.catalog.current(&id) {
                                            s.set_property_type(&name, None, cx);
                                        }
                                    })),
                            ),
                        (data.keys.len() + i, None),
                        &scroll,
                        self,
                    ),
                );
            }
            if p.unused.len() > p.unused_limit {
                let id = Arc::downgrade(token);
                rows = rows.child(
                    div()
                        .id("unused-more")
                        .role(Role::Button)
                        .text_sm()
                        .text_color(self.accent())
                        .cursor_pointer()
                        .child(lang.text("Показать ещё", "Show more"))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let p = catalog_mut!(s, owner, return);
                            if p.current(&id) {
                                p.unused_limit += PAGE;
                                cx.notify();
                            }
                        })),
                );
            }
        }
        let tint = self.selected();
        for &i in p.indices.iter().skip(p.page).take(PAGE) {
            let item = &data.keys[i];
            let open = p.expanded.filter(|(index, _)| *index == i);
            let id = Arc::downgrade(token);
            let preferred = self.workspace.property_type(&item.name);
            let mut observed = item.types.iter().copied().filter(|t| *t != "Пусто");
            let first = observed.next();
            let mixed = observed.next().is_some();
            let inferred = first
                .filter(|_| !mixed)
                .and_then(|label| TYPES.iter().find(|(_, l)| *l == label).map(|(f, _)| *f));
            let icon = property_icon(&item.name, preferred.or(inferred));
            let types = item
                .types
                .iter()
                .map(|&name| {
                    if name == "Пусто" {
                        lang.text("Пусто", "Empty")
                    } else {
                        TYPES
                            .iter()
                            .find(|(_, label)| name == *label)
                            .map_or(name, |(kind, _)| type_label(*kind, lang))
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let mut detail = preferred.map_or_else(
                || format!("{} · {types}", lang.text("В файлах", "In files")),
                |kind| {
                    format!(
                        "{} · {}. {} · {types}",
                        lang.text("При добавлении", "Default"),
                        type_label(kind, lang),
                        lang.text("В файлах", "In files")
                    )
                },
            );
            let mismatches = item.mismatches(preferred);
            if mismatches > 0 {
                detail.push_str(&format!(
                    " · {} {mismatches}",
                    lang.text("Расхождений", "Mismatches")
                ));
            }
            let label = format!(
                "{} · {} {} · {detail}",
                item.name,
                lang.text("файлов", "files"),
                item.files.len()
            );
            let stamp = id.clone();
            let row = div()
                .id(("catalog-key", i))
                .role(Role::Button)
                .aria_label(format!(
                    "{} · {}",
                    label,
                    if open.is_some() {
                        lang.text("развернуто", "expanded")
                    } else {
                        lang.text("свернуто", "collapsed")
                    }
                ))
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                })
                .cursor_pointer()
                .rounded_sm()
                .px_1()
                .py_1()
                .flex()
                .items_center()
                .gap_1()
                .text_sm()
                .hover(move |d| d.bg(tint))
                .when(open.is_some(), |d| d.bg(tint))
                .child(self.glyph(
                    if open.is_some() {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    12.,
                ))
                .child(self.glyph(icon, 15.))
                .when(mismatches > 0, |el| {
                    el.child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(self.accent())
                            .child("!"),
                    )
                })
                .child(div().min_w_0().flex_1().truncate().child(item.name.clone()))
                .child(
                    div()
                        .flex_none()
                        .px_1()
                        .text_xs()
                        .opacity(0.75)
                        .child(item.files.len().to_string()),
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    if !s.sidebar.catalog.current(&stamp) {
                        return;
                    }
                    let p = catalog_mut!(s, owner, return);
                    if p.current(&stamp) {
                        p.toggle(i);
                        cx.notify();
                    }
                }));
            let row = self.catalog_menu(
                row,
                owner,
                Some(i),
                item.name.clone(),
                id,
                !other_batch && data.recovery.is_none(),
                cx,
            );
            rows = rows.child(p.cursor.row(div().child(row), (i, None), &scroll, self));
            if open.is_some()
                || mixed
                || mismatches > 0
                || preferred.is_some_and(|f| inferred.is_some_and(|k| k != f))
            {
                rows = rows.child(div().pl_3().text_xs().opacity(0.75).child(detail));
            }
            let Some((_, start)) = open else {
                continue;
            };
            if !other_batch && data.recovery.is_none() {
                let id = Arc::downgrade(token);
                rows = rows.child(
                    div()
                        .id("rename-property-key")
                        .role(Role::Button)
                        .cursor_pointer()
                        .text_color(self.accent())
                        .pl_3()
                        .text_sm()
                        .child(lang.text("Переименовать в заметках…", "Rename in notes…"))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.sidebar.catalog.current(&id) {
                                s.begin_batch(Some(i), None, w, cx);
                            }
                        })),
                );
            }
            if item.name.trim() == item.name && !item.name.chars().any(char::is_control) {
                let mut options = div().pl_3().flex().flex_wrap().gap_1().text_xs();
                for (n, kind) in std::iter::once(None)
                    .chain(TYPES.iter().map(|(format, _)| Some(*format)))
                    .enumerate()
                {
                    let id = Arc::downgrade(token);
                    let name = item.name.clone();
                    options =
                        options.child(
                            div()
                                .id(("catalog-type", n))
                                .role(Role::Button)
                                .cursor_pointer()
                                .rounded_sm()
                                .px_1()
                                .py_1()
                                .when(kind == preferred, |d| d.bg(tint).text_color(self.accent()))
                                .hover(move |d| d.bg(tint))
                                .child(kind.map_or(
                                    self.appearance.language.text("Авто", "Auto"),
                                    |k| type_label(k, self.appearance.language),
                                ))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if s.sidebar.catalog.current(&id) {
                                        s.set_property_type(&name, kind, cx);
                                    }
                                })),
                        );
                }
                rows = rows
                    .child(div().pl_3().text_xs().child(lang.text(
                        "Тип при добавлении свойства",
                        "Default type for new properties",
                    )))
                    .child(options);
            }
            if self.workspace.search_enabled && !item.name.chars().any(char::is_control) {
                let key = item.name.clone();
                let id = Arc::downgrade(token);
                rows = rows.child(
                    div()
                        .id("catalog-search")
                        .cursor_pointer()
                        .text_sm()
                        .text_color(self.accent())
                        .pl_3()
                        .child(lang.text("Искать по свойству", "Search for property"))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if !s.sidebar.catalog.current(&id)
                                || !s.workspace.search_enabled
                                || (owner.is_none() && s.q.read(cx).is_composing())
                            {
                                return;
                            }
                            s.find_catalog_key(&key, w, cx);
                        })),
                );
            }
            for (n, path) in item.files.iter().enumerate().skip(start).take(FILES) {
                let path = path.to_string();
                let mismatch = item.file_mismatch(n, preferred);
                let caption = item
                    .file_format(n)
                    .map_or(lang.text("Без типа", "Unclassified"), |k| {
                        type_label(k, lang)
                    });
                let title = format!(
                    "{path} · {caption}{}",
                    if mismatch {
                        lang.text(" · Расхождение типов", " · Type mismatch")
                    } else {
                        ""
                    }
                );
                let id = Arc::downgrade(token);
                rows = rows.child(
                    p.cursor.row(
                        div().child(
                            div()
                                .id(("catalog-file", n))
                                .role(Role::Button)
                                .aria_label(title.clone())
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(title.clone())
                                        .build(w, cx)
                                })
                                .pl_3()
                                .py_1()
                                .text_sm()
                                .cursor_pointer()
                                .hover(move |d| d.bg(tint))
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(div().min_w_0().flex_1().truncate().child(path.clone()))
                                .child(
                                    div()
                                        .text_xs()
                                        .flex_none()
                                        .when(mismatch, |el| {
                                            el.text_color(self.accent())
                                                .font_weight(FontWeight::BOLD)
                                        })
                                        .child(if mismatch {
                                            format!("! {caption}")
                                        } else {
                                            caption.to_owned()
                                        }),
                                )
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if s.sidebar.catalog.current(&id) && s.v.contains_note(&path) {
                                        s.open_catalog_note(path.clone(), w, cx);
                                    }
                                })),
                        ),
                        (i, Some(n)),
                        &scroll,
                        self,
                    ),
                );
            }
            if item.files.len() > FILES {
                rows = rows.child(self.catalog_pages(
                    owner,
                    Some(i),
                    start,
                    item.files.len(),
                    token,
                    cx,
                ));
            }
        }
        if p.indices.len() > PAGE {
            header =
                header.child(self.catalog_pages(owner, None, p.page, p.indices.len(), token, cx));
        }
        (header, rows, scroll)
    }

    fn catalog_pages(
        &self,
        owner: Option<WindowId>,
        key: Option<usize>,
        start: usize,
        len: usize,
        token: &Arc<()>,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let size = if key.is_some() { FILES } else { PAGE };
        let mut bar = div().flex().gap_2().text_xs().child(format!(
            "{}–{} {} {len}",
            start + 1,
            len.min(start + size),
            lang.text("из", "of")
        ));
        for (label, next) in [
            (lang.text("Назад", "Previous"), start.checked_sub(size)),
            (
                lang.text("Далее", "Next"),
                (start + size < len).then_some(start + size),
            ),
        ] {
            let Some(next) = next else {
                continue;
            };
            let id = Arc::downgrade(token);
            bar = bar.child(
                div()
                    .id((label, usize::from(key.is_some())))
                    .text_color(self.accent())
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let p = catalog_mut!(s, owner, return);
                        if !p.current(&id) {
                            return;
                        }
                        if let Some(index) = key {
                            p.expanded = Some((index, next));
                            p.cursor.select(Some((index, Some(next))));
                        } else {
                            p.cursor.select(None);
                            p.page = next;
                            p.expanded = None;
                            p.scroll = ScrollHandle::new();
                        }
                        cx.notify();
                    })),
            );
        }
        bar
    }
}
