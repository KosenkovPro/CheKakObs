use super::*;
mod batch;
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
const FILES: usize = 12;

#[derive(Default)]
pub(crate) struct CatalogPanel {
    pub(crate) active: bool,
    batch: Option<batch::Batch>,
    epoch: u64,
    outcome: Option<(String, Option<vault::Result<()>>)>,
    input: Option<Entity<InputState>>,
    tree: Weak<Vault>,
    token: Option<Arc<()>>,
    watch: Option<Arc<vault::QueryWatch>>,
    checking: bool,
    data: Option<vault::Result<Arc<Catalog>>>,
    force: bool,
    by_count: bool,
    indices: Vec<usize>,
    unused: Vec<String>,
    unused_limit: usize,
    page: usize,
    expanded: Option<(usize, usize)>,
    scroll: ScrollHandle,
}

impl CatalogPanel {
    // A layout change may close the panel while the vault worker is still writing.
    pub(crate) fn reset_view(&mut self) {
        let outcome = self.outcome.take();
        *self = Self {
            outcome,
            ..Default::default()
        };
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
    fn current(&self, id: &Weak<()>) -> bool {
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
        let old_page = self.page;
        let scroll = self.scroll.clone();
        let anchor = self.expanded.and_then(|(i, start)| {
            let item = self.data.as_ref()?.as_ref().ok()?.keys.get(i)?;
            Some((item.folded.clone(), item.files.get(start)?.clone(), start))
        });
        self.epoch = next_epoch();
        self.data = Some(data);
        self.filter(workspace, cx);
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
    }
    fn filter(&mut self, workspace: &vault::Workspace, cx: &App) {
        self.scroll = ScrollHandle::new();
        self.expanded = None;
        self.page = 0;
        self.indices.clear();
        self.unused.clear();
        self.unused_limit = PAGE;
        let Some(Ok(data)) = &self.data else {
            return;
        };
        let query = self
            .input
            .as_ref()
            .map(|q| q.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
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
            self.indices
                .sort_by_key(|&i| std::cmp::Reverse(data.keys[i].files.len()));
        }
    }
}

impl Desk {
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
                if kind.is_none() {
                    self.sidebar.catalog.unused.retain(|name| name != &key);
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
            || self.q.read(cx).is_composing()
        {
            return;
        }
        let key = name.replace('\\', "\\\\").replace('"', "\\\"");
        self.parked_query = None;
        self.search_open = true;
        self.term = format!("[\"{key}\"]");
        self.q
            .update(cx, |q, cx| q.set_value(self.term.clone(), w, cx));
        self.bookmarks = false;
        self.left = true;
        self.offset = 0;
        self.refresh(cx);
    }

    pub(super) fn catalog_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.batch_key(e, w, cx) {
            return true;
        }
        let p = &mut self.sidebar.catalog;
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
        match e.keystroke.key.as_str() {
            "escape" if !e.is_held => {
                if p.expanded.take().is_some() {
                    cx.notify();
                } else if !input.read(cx).value().is_empty() {
                    input.update(cx, |q, cx| q.set_value("", w, cx));
                } else {
                    self.focus_document(w, cx);
                }
            }
            "enter" if !e.is_held => {
                if let Some(Ok(data)) = &p.data
                    && let Some(&first) = p.indices.get(p.page)
                {
                    let i = p.expanded.map_or(first, |(i, _)| i);
                    if e.keystroke.modifiers.control || e.keystroke.modifiers.platform {
                        let name = data.keys[i].name.clone();
                        self.find_catalog_key(&name, w, cx);
                    } else {
                        p.expanded = if p.expanded.is_none() {
                            Some((i, 0))
                        } else {
                            None
                        };
                        cx.notify();
                    }
                }
            }
            "enter" | "escape" => (),
            _ => return true,
        }
        w.prevent_default();
        cx.stop_propagation();
        true
    }

    pub(crate) fn sync_property_catalog(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let visible = self.workspace.properties
            && self.sidebar_visible()
            && self.right_tab() == RightTab::Properties;
        let panel = &mut self.sidebar.catalog;
        if !self.workspace.properties {
            panel.reset_view();
            return false;
        }
        if !visible || !panel.active {
            panel.invalidate();
            panel.batch = None;
            panel.data = None;
            panel.indices.clear();
            return false;
        }
        if panel.writing() {
            return true;
        }
        if panel.input.is_none() {
            let input =
                cx.new(|cx| InputState::new(w, cx).placeholder("Найти свойство в хранилище"));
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
            return true;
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
        true
    }

    pub(crate) fn poll_property_catalog(&mut self, cx: &mut Context<Self>) {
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
        let p = &self.sidebar.catalog;
        if p.writing() {
            return (
                div().p_2().child("Запись изменений…"),
                div(),
                p.scroll.clone(),
            );
        }
        if let Some(b) = &p.batch {
            return self.batch_view(b, cx);
        }
        let mut header = div().flex().flex_col().gap_1().px_2().py_1();
        let mut rows = div().flex().flex_col().gap_1();
        let scroll = p.scroll.clone();
        if let Some(q) = &p.input {
            header = header.child(Input::new(q));
        }
        let mut controls = div().flex().items_center().gap_2().text_sm();
        for (id, label, sort) in [
            (
                "catalog-order",
                if p.by_count {
                    "По количеству"
                } else {
                    "По имени"
                },
                true,
            ),
            ("catalog-refresh", "Обновить", false),
        ] {
            controls = controls.child(
                div()
                    .id(id)
                    .role(Role::Button)
                    .cursor_pointer()
                    .text_color(self.accent())
                    .child(label)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let p = &mut s.sidebar.catalog;
                        if sort {
                            p.by_count = !p.by_count;
                            p.filter(&s.workspace, cx);
                        } else {
                            p.force = true;
                            p.invalidate();
                        }
                        cx.notify();
                    })),
            );
        }
        header = header.child(controls);
        let data = match &p.data {
            Some(Ok(data)) => data,
            Some(Err(e)) => return (header, rows.child(e.clone()), scroll),
            None => return (header, rows.child("Собираю свойства…"), scroll),
        };
        let Some(token) = &p.token else {
            return (header, rows, scroll);
        };
        header = header.child(div().text_xs().child(format!(
            "Свойств · {}   Заметок · {}",
            p.indices.len(),
            data.scanned
        )));
        if data.recovery.is_some() {
            let id = Arc::downgrade(token);
            header = header.child(
                div()
                    .id("recover-property-rename")
                    .role(Role::Button)
                    .cursor_pointer()
                    .text_color(self.accent())
                    .child("Проверить незавершённое переименование")
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.sidebar.catalog.current(&id) {
                            s.begin_batch(None, None, w, cx);
                        }
                    })),
            );
        }
        if p.watch.is_none() {
            header = header.child(div().text_xs().child("Обновление…"));
        }
        if data.skipped > 0 {
            header = header.child(
                div()
                    .text_xs()
                    .child(format!("Не разобрано заметок · {}", data.skipped)),
            );
        }
        if p.indices.is_empty() && p.unused.is_empty() {
            rows = rows.child("Свойства не найдены");
        }
        if p.page == 0 && !p.unused.is_empty() {
            rows = rows.child(div().text_xs().child(format!(
                "Настроены, но не найдены в индексе · {}",
                p.unused.len()
            )));
            for (i, key) in p.unused.iter().take(p.unused_limit).enumerate() {
                let Some((name, kind)) = self.workspace.property_types.get(key) else {
                    continue;
                };
                let name = name.clone();
                let id = Arc::downgrade(token);
                rows = rows.child(
                    div()
                        .id(("catalog-forget", i))
                        .role(Role::Button)
                        .text_sm()
                        .text_color(self.accent())
                        .cursor_pointer()
                        .child(format!("{name} · {} · Сбросить тип", type_label(*kind)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.sidebar.catalog.current(&id) {
                                s.set_property_type(&name, None, cx);
                            }
                        })),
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
                        .child("Показать ещё")
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let p = &mut s.sidebar.catalog;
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
            let types = item.types.iter().copied().collect::<Vec<_>>().join(", ");
            let types = if let Some(kind) = preferred {
                format!("{} · В файлах — {types}", type_label(kind))
            } else {
                types
            };
            rows = rows.child(
                div()
                    .id(("catalog-key", i))
                    .role(Role::Button)
                    .cursor_pointer()
                    .rounded_md()
                    .p_1()
                    .hover(move |d| d.bg(tint))
                    .when(open.is_some(), |d| d.bg(tint))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(if open.is_some() { "▾" } else { "▸" })
                            .child(div().flex_1().min_w_0().truncate().child(item.name.clone()))
                            .child(div().text_xs().child(item.files.len().to_string())),
                    )
                    .child(div().pl_3().text_xs().opacity(0.7).child(types))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let p = &mut s.sidebar.catalog;
                        if p.current(&id) {
                            p.expanded = if open.is_some() { None } else { Some((i, 0)) };
                            cx.notify();
                        }
                    })),
            );
            let Some((_, start)) = open else {
                continue;
            };
            if data.recovery.is_none() {
                let id = Arc::downgrade(token);
                rows = rows.child(
                    div()
                        .id("rename-property-key")
                        .role(Role::Button)
                        .cursor_pointer()
                        .text_color(self.accent())
                        .pl_3()
                        .text_sm()
                        .child("Переименовать в заметках…")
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
                    options = options.child(
                        div()
                            .id(("catalog-type", n))
                            .role(Role::Button)
                            .cursor_pointer()
                            .rounded_sm()
                            .px_1()
                            .py_1()
                            .when(kind == preferred, |d| d.bg(tint).text_color(self.accent()))
                            .hover(move |d| d.bg(tint))
                            .child(kind.map_or("Авто", type_label))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if s.sidebar.catalog.current(&id) {
                                    s.set_property_type(&name, kind, cx);
                                }
                            })),
                    );
                }
                rows = rows
                    .child(div().pl_3().text_xs().child("Тип при добавлении свойства"))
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
                        .child("Искать по свойству")
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if !s.sidebar.catalog.current(&id)
                                || !s.workspace.search_enabled
                                || s.q.read(cx).is_composing()
                            {
                                return;
                            }
                            s.find_catalog_key(&key, w, cx);
                        })),
                );
            }
            for (n, path) in item.files.iter().enumerate().skip(start).take(FILES) {
                let path = path.to_string();
                let id = Arc::downgrade(token);
                rows = rows.child(
                    div()
                        .id(("catalog-file", n))
                        .pl_3()
                        .py_1()
                        .text_sm()
                        .cursor_pointer()
                        .hover(move |d| d.bg(tint))
                        .truncate()
                        .child(path.clone())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.sidebar.catalog.current(&id) && s.v.contains_note(&path) {
                                s.action(Cmd::Open(path.clone()), w, cx);
                            }
                        })),
                );
            }
            if item.files.len() > FILES {
                rows = rows.child(self.catalog_pages(Some(i), start, item.files.len(), token, cx));
            }
        }
        if p.indices.len() > PAGE {
            header = header.child(self.catalog_pages(None, p.page, p.indices.len(), token, cx));
        }
        (header, rows, scroll)
    }

    fn catalog_pages(
        &self,
        key: Option<usize>,
        start: usize,
        len: usize,
        token: &Arc<()>,
        cx: &Context<Self>,
    ) -> Div {
        let size = if key.is_some() { FILES } else { PAGE };
        let mut bar = div().flex().gap_2().text_xs().child(format!(
            "{}–{} из {len}",
            start + 1,
            len.min(start + size)
        ));
        for (label, next) in [
            ("Назад", start.checked_sub(size)),
            ("Далее", (start + size < len).then_some(start + size)),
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
                        let p = &mut s.sidebar.catalog;
                        if !p.current(&id) {
                            return;
                        }
                        if let Some(index) = key {
                            p.expanded = Some((index, next));
                        } else {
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
