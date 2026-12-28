use super::*;
mod mcp;
pub(crate) use mcp::RecoverySession;
use std::ops::Deref;

pub(super) trait Entry:
    Clone + Into<vault::RecoveryVersion> + Send + Sync + 'static
{
    const TRASH: bool;
    fn scan(v: &Vault, cancel: impl Fn() -> bool) -> vault::Result<vault::RecoveryListing<Self>>;
    fn path(&self) -> &str;
    fn same(&self, other: &Self) -> bool;
    fn list(d: &mut Desk) -> Option<&mut List<Self>>;
    fn restore(
        &self,
        v: &mut Vault,
        preview: &vault::RecoveryPreview,
    ) -> vault::Result<(String, Option<Note>)>;
}
impl Entry for Snapshot {
    const TRASH: bool = false;
    fn same(&self, other: &Self) -> bool {
        self.same_entry(other)
    }
    fn scan(v: &Vault, cancel: impl Fn() -> bool) -> vault::Result<vault::RecoveryListing<Self>> {
        v.draft_listing(cancel)
    }
    fn path(&self) -> &str {
        &self.path
    }
    fn list(d: &mut Desk) -> Option<&mut List<Self>> {
        d.drafts.as_mut()
    }
    fn restore(
        &self,
        v: &mut Vault,
        preview: &vault::RecoveryPreview,
    ) -> vault::Result<(String, Option<Note>)> {
        v.recover_note_copy_prepared(preview)
    }
}
impl Entry for vault::Deleted {
    const TRASH: bool = true;
    fn same(&self, other: &Self) -> bool {
        self == other
    }
    fn scan(v: &Vault, cancel: impl Fn() -> bool) -> vault::Result<vault::RecoveryListing<Self>> {
        v.trash_listing(cancel)
    }
    fn path(&self) -> &str {
        &self.path
    }
    fn list(d: &mut Desk) -> Option<&mut List<Self>> {
        d.trash.as_mut()
    }
    fn restore(
        &self,
        v: &mut Vault,
        preview: &vault::RecoveryPreview,
    ) -> vault::Result<(String, Option<Note>)> {
        if !preview.original_folder() {
            return Err("Исходная папка недоступна".into());
        }
        v.undelete_prepared(self)
    }
}

const PAGE_BYTES: usize = 8192;

pub(super) struct List<T> {
    cursor: usize,
    preview_focus: FocusHandle,
    text_scroll: ScrollHandle,
    items: Arc<Vec<T>>,
    paths: Arc<Vec<String>>,
    all: Arc<Vec<usize>>,
    query: Option<String>,
    filtering: Option<Arc<()>>,
    anchor: Option<T>,
    anchor_index: Option<usize>,
    matches: Arc<Vec<usize>>,
    input: Entity<InputState>,
    _subscription: Subscription,
    loading: Option<Arc<()>>,
    error: Option<String>,
    skipped: usize,
    selected: Option<usize>,
    stamp: Arc<()>,
    loaded: Option<vault::Result<Arc<vault::RecoveryPreview>>>,
    writing: bool,
    saved: Option<String>,
    page: usize,
    scroll: UniformListScrollHandle,
}
impl<T> Deref for List<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.items
    }
}
#[derive(Clone, Copy)]
enum Action {
    Show(Option<usize>),
    Page(usize),
    Restore,
    Copy,
}
pub(super) type Receipt = std::rc::Rc<std::cell::OnceCell<vault::Result<String>>>;
type RecoveryJob = Task<Option<vault::Result<(String, Option<Note>)>>>;

impl Desk {
    // Both callers detach the continuation. Closing a panel cannot cancel a
    // confirmed write, and the exit guard counts writes from earlier sessions.
    pub(super) fn start_recovery(
        &mut self,
        operation: impl FnOnce(&mut Vault) -> vault::Result<(String, Option<Note>)> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> vault::Result<RecoveryJob> {
        let job = self.start_prepared_recovery(move |v| (operation(v), ()), cx)?;
        Ok(cx.spawn(async move |_, _| job.await.map(|(result, ())| result)))
    }

    pub(super) fn check_recovery_write(&self) -> vault::Result<()> {
        if self.move_progress.is_some() || self.pairing.is_some() {
            return Err("Завершите синхронизацию или перемещение файлов".into());
        }
        if self.recovery_in_progress() {
            return Err("Уже выполняется восстановление файла".into());
        }
        Ok(())
    }

    // Keep the exact Note returned by a writer. Reopening its path here
    // could bind the editor to bytes supplied by a concurrent replacement.
    pub(super) fn start_prepared_recovery<T: Send + 'static>(
        &mut self,
        operation: impl FnOnce(&mut Vault) -> (vault::Result<(String, Option<Note>)>, T)
        + Send
        + 'static,
        cx: &mut Context<Self>,
    ) -> vault::Result<Task<Option<(vault::Result<(String, Option<Note>)>, T)>>> {
        self.check_recovery_write()?;
        let base = self.v.clone();
        let session = self.vault_session.clone();
        let receipt = self.recovery_receipt.take();
        self.pending_recoveries.push(base.clone());
        self.status = "Проверяем и восстанавливаем файл…".into();
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let mut next = (*base).clone();
            let (result, payload) = operation(&mut next);
            (base, next, result, payload)
        });
        Ok(cx.spawn(async move |this, cx| {
            let (base, next, mut result, payload) = job.await;
            let current = this.update(cx, |d, cx| {
                d.pending_recoveries.retain(|v| !Arc::ptr_eq(v, &base));
                if !Arc::ptr_eq(&session, &d.vault_session) {
                    return false;
                }
                if let Ok((_, note)) = &mut result {
                    if Arc::ptr_eq(&base, &d.v) {
                        d.v = Arc::new(next);
                        d.refresh_visible_graphs(cx);
                        d.refresh(cx);
                    } else {
                        // Let the watcher merge the copy into the newer index.
                        *note = None;
                    }
                }
                if let Some(receipt) = receipt {
                    let _ = receipt.set(
                        result
                            .as_ref()
                            .map(|(path, _)| path.clone())
                            .map_err(Clone::clone),
                    );
                }
                d.status = match &result {
                    Ok((path, _)) => format!("Восстановлено · {path}"),
                    Err(e) => e.clone(),
                };
                cx.notify();
                true
            });
            current.unwrap_or(false).then_some((result, payload))
        }))
    }
}

impl<T: Entry> List<T> {
    pub(super) fn load(
        previous: Option<Self>,
        v: Arc<Vault>,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Self {
        // Reuse the field only on a refresh of this panel in the same vault.
        // Keep its selection and undo history, but never carry over preview bytes.
        let (input, subscription, anchor) = if let Some(old) = previous {
            let anchor = old.current().cloned().or(old.anchor);
            (old.input, old._subscription, anchor)
        } else {
            let input = cx.new(|cx| InputState::new(w, cx).placeholder("Фильтр по имени или пути"));
            let subscription = cx.subscribe(
                &input,
                |d, field, event: &gpui_component::input::InputEvent, cx| {
                    if matches!(event, gpui_component::input::InputEvent::Change)
                        && let Some(list) =
                            T::list(d).filter(|l| l.input == field && l.selected.is_none())
                    {
                        list.filter(cx);
                        cx.notify();
                    }
                },
            );
            (input, subscription, None)
        };
        input.update(cx, |field, cx| field.focus(w, cx));
        let target = anchor.clone();
        // Only the list owns this token. Rendered controls and worker tasks
        // cannot keep a scan alive after the panel is replaced.
        let owner = Arc::new(());
        let request = Arc::downgrade(&owner);
        let cancel = request.clone();
        let job = cx.background_executor().spawn(async move {
            let cancelled = || cancel.strong_count() == 0;
            if cancelled() {
                return None;
            }
            let rows = T::scan(&v, cancelled);
            if cancelled() {
                return None;
            }
            Some(rows.map(|listing| {
                let items = listing.entries;
                let paths = items
                    .iter()
                    .take_while(|_| !cancelled())
                    .map(|r| r.path().to_lowercase())
                    .collect::<Vec<_>>();
                let index = target.as_ref().and_then(|old| {
                    items
                        .iter()
                        .take_while(|_| !cancelled())
                        .position(|row| row.same(old))
                });
                let all = (0..paths.len()).collect::<Vec<_>>();
                (items, paths, all, index, listing.skipped)
            }))
        });
        cx.spawn(async move |this, cx| {
            let Some(result) = job.await else { return };
            let _ = this.update(cx, |d, cx| {
                let Some(list) = T::list(d).filter(|l| {
                    l.loading
                        .as_ref()
                        .is_some_and(|id| request.ptr_eq(&Arc::downgrade(id)))
                }) else {
                    return;
                };
                list.loading = None;
                match result {
                    Ok((rows, paths, all, index, skipped)) => {
                        list.skipped = skipped;
                        list.items = Arc::new(rows);
                        list.paths = Arc::new(paths);
                        list.all = Arc::new(all);
                        list.anchor_index = index;
                        list.filter(cx);
                    }
                    Err(e) => list.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        Self {
            cursor: 0,
            preview_focus: cx.focus_handle(),
            text_scroll: Default::default(),
            items: Default::default(),
            paths: Default::default(),
            all: Default::default(),
            query: None,
            filtering: None,
            anchor,
            anchor_index: None,
            matches: Default::default(),
            input,
            _subscription: subscription,
            loading: Some(owner),
            error: None,
            skipped: 0,
            selected: None,
            stamp: Arc::new(()),
            loaded: None,
            writing: false,
            saved: None,
            page: 0,
            scroll: Default::default(),
        }
    }

    fn current(&self) -> Option<&T> {
        self.matches
            .get(self.cursor)
            .and_then(|&i| self.items.get(i))
    }

    fn set_matches(&mut self, matches: Arc<Vec<usize>>) {
        self.cursor = self
            .anchor_index
            .and_then(|i| matches.binary_search(&i).ok())
            .unwrap_or_default();
        self.matches = matches;
        if self.cursor > 0 {
            self.scroll
                .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        }
        self.anchor = None;
        self.anchor_index = None;
        self.filtering = None;
    }

    fn filter(&mut self, cx: &mut Context<Desk>) {
        if self.loading.is_some() || self.error.is_some() {
            return;
        }
        let query = self.input.read(cx).value().trim().to_lowercase();
        if self.query.as_ref() == Some(&query) {
            return;
        }
        if let Some(&i) = self.matches.get(self.cursor) {
            self.anchor_index = Some(i);
            self.anchor = Some(self.items[i].clone());
        }
        // Invalidate clicks and Enter immediately, even before the next paint.
        self.stamp = Arc::new(());
        self.scroll = Default::default();
        self.matches = Default::default();
        self.query = Some(query.clone());
        if query.is_empty() || self.paths.is_empty() {
            self.set_matches(self.all.clone());
            return;
        }

        // Rendered controls hold the click stamp, so cancellation needs its own owner.
        let owner = Arc::new(());
        let request = Arc::downgrade(&owner);
        self.filtering = Some(owner);
        let cancel = request.clone();
        let paths = self.paths.clone();
        let job = cx.background_executor().spawn(async move {
            let mut rows = Vec::new();
            for (i, path) in paths.iter().enumerate() {
                if i % 128 == 0 && cancel.strong_count() == 0 {
                    return None;
                }
                if path.contains(&query) {
                    rows.push(i);
                }
            }
            Some(Arc::new(rows))
        });
        cx.spawn(async move |this, cx| {
            let Some(rows) = job.await else { return };
            let _ = this.update(cx, |d, cx| {
                let Some(list) = T::list(d).filter(|l| {
                    l.filtering
                        .as_ref()
                        .is_some_and(|id| request.ptr_eq(&Arc::downgrade(id)))
                }) else {
                    return;
                };
                list.set_matches(rows);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn focused(&self, w: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(w) || self.preview_focus.is_focused(w)
    }

    pub(super) fn key(
        d: &mut Desk,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        let Some(list) = T::list(d).filter(|l| l.focused(w, cx)) else {
            return false;
        };
        // Leave text editing shortcuts and IME preedit to the input. Never
        // dispatch them to the note underneath the recovery panel.
        if list.input.read(cx).is_composing() || e.keystroke.modifiers != Modifiers::default() {
            return true;
        }
        let key = e.keystroke.key.as_str();
        let preview = list.selected.is_some();
        let handled = if preview {
            matches!(
                key,
                "escape"
                    | "left"
                    | "right"
                    | "home"
                    | "end"
                    | "up"
                    | "down"
                    | "pageup"
                    | "pagedown"
                    | "space"
            )
        } else {
            matches!(
                key,
                "escape" | "enter" | "up" | "down" | "pageup" | "pagedown"
            )
        };
        if !handled {
            return true;
        }
        cx.stop_propagation();
        w.prevent_default();
        if e.is_held && matches!(key, "escape" | "enter") {
            return true;
        }
        let stamp = list.stamp.clone();
        if preview {
            let last = list
                .loaded
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .map_or(0, |p| p.text.len().saturating_sub(1) / PAGE_BYTES);
            let action = match key {
                "escape" => Action::Show(None),
                "left" => Action::Page(list.page.saturating_sub(1)),
                "right" => Action::Page((list.page + 1).min(last)),
                _ => {
                    let scroll = &list.text_scroll;
                    let y = scroll.offset().y;
                    let min = -scroll.max_offset().y;
                    let step = (scroll.bounds().size.height - px(32.)).max(px(32.));
                    let next = match key {
                        "home" => px(0.),
                        "end" => min,
                        "up" => y + px(32.),
                        "down" => y - px(32.),
                        "pageup" => y + step,
                        _ => y - step,
                    };
                    scroll.set_offset(point(px(0.), next.clamp(min, px(0.))));
                    cx.notify();
                    return true;
                }
            };
            Self::act(d, &stamp, action, w, cx);
        } else if key == "escape" {
            if list.input.read(cx).value().is_empty() {
                d.action(Cmd::Cancel, w, cx);
            } else {
                list.input.update(cx, |q, cx| q.set_value("", w, cx));
            }
        } else if let Some(&i) = list.matches.get(list.cursor) {
            if key == "enter" {
                Self::act(d, &stamp, Action::Show(Some(i)), w, cx);
            } else {
                let step = match key {
                    "pageup" => -10,
                    "pagedown" => 10,
                    "up" => -1,
                    _ => 1,
                };
                list.cursor = list
                    .cursor
                    .saturating_add_signed(step)
                    .min(list.matches.len() - 1);
                list.scroll
                    .scroll_to_item(list.cursor, ScrollStrategy::Nearest);
                cx.notify();
            }
        }
        true
    }

    #[cfg(test)]
    pub(super) fn exercise(d: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) -> bool {
        let Some(list) = T::list(d) else {
            assert!(!d.tabs.is_empty(), "Recovery closed without opening a note");
            return true;
        };
        if list.writing {
            return false;
        }
        assert!(list.saved.is_none(), "Recovery did not navigate");
        assert!(list.error.is_none(), "{:?}", list.error);
        if list.loading.is_some() || list.filtering.is_some() {
            return false;
        }
        let stamp = list.stamp.clone();
        let i = list.matches[0];
        assert_eq!(
            list.items[i].path(),
            if T::TRASH { "A.md" } else { "Lost.md" }
        );
        if list.selected.is_none() {
            Self::act(d, &stamp, Action::Show(Some(i)), w, cx);
            return false;
        }
        let Some(result) = &list.loaded else {
            return false;
        };
        let preview = result.as_ref().unwrap();
        assert_eq!(
            preview.text,
            if T::TRASH {
                "UPDATED"
            } else {
                "текст\nчерновика"
            }
        );
        Self::act(d, &stamp, Action::Restore, w, cx);
        false
    }

    fn act(d: &mut Desk, stamp: &Arc<()>, action: Action, w: &mut Window, cx: &mut Context<Desk>) {
        if d.move_progress.is_some() || d.review.is_some() || !d.sidebar_visible() {
            return;
        }
        if matches!(action, Action::Restore | Action::Copy) && d.wait_for_recovery(cx) {
            return;
        }
        let Some(list) = T::list(d).filter(|l| Arc::ptr_eq(stamp, &l.stamp)) else {
            return;
        };
        cx.notify();
        match action {
            Action::Show(index) => {
                if index.is_none() && T::TRASH && list.saved.is_some() {
                    d.action(Cmd::Trash, w, cx);
                    return;
                }
                list.stamp = Arc::new(());
                list.selected = index;
                list.loaded = None;
                list.writing = false;
                list.saved = None;
                list.page = 0;
                list.text_scroll = Default::default();
                let Some(i) = index else {
                    list.input.update(cx, |q, cx| q.focus(w, cx));
                    return;
                };
                list.cursor = list.matches.binary_search(&i).unwrap_or_default();
                list.preview_focus.focus(w, cx);
                let item = list.items[i].clone();
                let token = Arc::downgrade(&list.stamp);
                let v = d.v.clone();
                let version = item.into();
                let job = cx
                    .background_executor()
                    .spawn(async move { v.preview_recovery(&version) });
                cx.spawn(async move |this, cx| {
                    let loaded = job.await;
                    let _ = this.update(cx, |d, cx| {
                        if let Some(list) =
                            T::list(d).filter(|l| token.ptr_eq(&Arc::downgrade(&l.stamp)))
                        {
                            list.loaded = Some(loaded.map(Arc::new));
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            Action::Page(page) => {
                if page != list.page {
                    list.text_scroll = Default::default();
                    list.page = page;
                }
                list.preview_focus.focus(w, cx);
            }
            Action::Restore | Action::Copy => {
                if list.writing || list.saved.is_some() {
                    return;
                }
                let Some(Ok(preview)) = list.loaded.as_ref().cloned() else {
                    return;
                };
                let Some(entry) = list.selected.and_then(|i| list.get(i)).cloned() else {
                    return;
                };
                list.preview_focus.focus(w, cx);
                list.stamp = Arc::new(());
                let token = Arc::downgrade(&list.stamp);
                let job = d.start_recovery(
                    move |v| match action {
                        Action::Copy => v.recover_note_copy_prepared(&preview),
                        _ => entry.restore(v, &preview),
                    },
                    cx,
                );
                let job = match job {
                    Ok(job) => job,
                    Err(e) => {
                        d.status = e;
                        return;
                    }
                };
                T::list(d).unwrap().writing = true;
                let window = w.window_handle();
                cx.spawn(async move |this, cx| {
                    let Some(result) = job.await else { return };
                    let _ = window.update(cx, |_, w, cx| {
                        let _ = this.update(cx, |d, cx| {
                            let visible = d.sidebar_visible()
                                && d.review.is_none()
                                && d.picker.is_none()
                                && d.pairing.is_none()
                                && d.move_progress.is_none();
                            let Some(list) =
                                T::list(d).filter(|l| token.ptr_eq(&Arc::downgrade(&l.stamp)))
                            else {
                                return;
                            };
                            list.writing = false;
                            cx.notify();
                            match result {
                                Err(e) => list.loaded = Some(Err(e)),
                                Ok((path, note)) => {
                                    list.saved = Some(path.clone());
                                    if visible && list.preview_focus.is_focused(w) && note.is_some()
                                    {
                                        d.offset = 0;
                                        d.navigate_prepared(path, false, note, w, cx);
                                    }
                                }
                            }
                        });
                    });
                })
                .detach();
            }
        }
    }

    pub(super) fn view(&self, d: &Desk, width: Pixels, cx: &Context<Desk>) -> Stateful<Div> {
        let hover = d.chrome_hover();
        let active = d.panel_active();
        let muted = d.muted_text();
        let accent = d.accent();
        let button = |id: usize, label: String, action: Action| {
            let stamp = self.stamp.clone();
            div()
                .id(("recovery-action", id))
                .role(Role::Button)
                .aria_label(label.clone())
                .cursor_pointer()
                .rounded_sm()
                .text_sm()
                .px_2()
                .py_1()
                .hover(move |b| b.bg(hover))
                .child(label)
                .on_click(cx.listener(move |d, _, w, cx| Self::act(d, &stamp, action, w, cx)))
        };
        let mut panel = div()
            .id(if T::TRASH { "trash" } else { "drafts" })
            .track_focus(&self.preview_focus)
            .w(width)
            .h_full()
            .min_h_0()
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .bg(d.panel())
            .p_2()
            .text_sm();
        let Some(i) = self.selected else {
            let (title, empty, reload) = if T::TRASH {
                ("Корзина", "Корзина пуста", Cmd::Trash)
            } else {
                ("Черновики", "Нет черновиков", Cmd::Drafts)
            };
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(d.btn(61001, "Обновить".into(), reload, cx))
                    .child(d.btn(61002, "×".into(), Cmd::Cancel, cx)),
            );
            panel = panel.child(Input::new(&self.input));
            if let Some(e) = &self.error {
                return panel.child(e.clone());
            }
            if self.loading.is_some() {
                return panel.child("Загрузка версий…");
            }
            if self.skipped > 0 {
                panel = panel.child(div().text_sm().child(format!(
                    "Пропущено записей · {}. Не удалось прочитать или проверить данные. Файлы оставлены на месте.",
                    self.skipped
                )));
                if self.is_empty() {
                    return panel;
                }
            }
            if self.is_empty() {
                return panel.child(empty);
            }
            if self.filtering.is_some() {
                return panel.child("Поиск по пути…");
            }
            if self.matches.is_empty() {
                return panel.child("Нет совпадений");
            }
            let items = self.items.clone();
            let indices = self.matches.clone();
            let stamp = self.stamp.clone();
            panel = panel.child(div().text_xs().text_color(muted).child(format!(
                "Версий {} из {} · ↑ ↓ · Enter",
                indices.len(),
                items.len()
            )));
            let cursor = self.cursor;
            let rows = uniform_list(
                "recovery-entries",
                indices.len(),
                cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|row| {
                            let i = *indices.get(row)?;
                            let v: vault::RecoveryVersion = items.get(i)?.clone().into();
                            let stamp = stamp.clone();
                            let path = v.path().to_owned();
                            Some(
                                div()
                                    .id(("recovery-entry", i))
                                    .role(Role::Button)
                                    .aria_label(format!("{} · {}", path, v.label()))
                                    .cursor_pointer()
                                    .h(px(52.))
                                    .w_full()
                                    .overflow_hidden()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .when(row == cursor, |b| b.bg(active).text_color(accent))
                                    .when(row != cursor, |b| b.hover(move |b| b.bg(hover)))
                                    .child(div().truncate().child(path.clone()))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(muted)
                                            .child(v.label()),
                                    )
                                    .tooltip(move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(path.clone())
                                            .build(w, cx)
                                    })
                                    .on_click(cx.listener(move |d, _, w, cx| {
                                        Self::act(d, &stamp, Action::Show(Some(i)), w, cx)
                                    })),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0()
            .w_full();
            return panel.child(rows);
        };
        let version: vault::RecoveryVersion = self.items[i].clone().into();
        panel = panel
            .child(button(0, "← К списку · Esc".into(), Action::Show(None)))
            .child(div().text_color(accent).child(version.path().to_owned()))
            .child(div().text_xs().child(version.label()));
        if self.writing {
            return panel.child("Восстановление файла…");
        }
        if let Some(path) = &self.saved {
            panel = panel.child(format!("Восстановлено · {path}"));
            if d.v.contains_note(path) {
                panel =
                    panel.child(d.btn(61004, "Открыть файл".into(), Cmd::Open(path.clone()), cx));
            }
            return panel;
        }
        let preview = match &self.loaded {
            None => return panel.child("Открываем версию…"),
            Some(Err(e)) => {
                return panel.child(e.clone()).child(d.btn(
                    61003,
                    "Обновить список".into(),
                    if T::TRASH { Cmd::Trash } else { Cmd::Drafts },
                    cx,
                ));
            }
            Some(Ok(p)) => p,
        };
        panel = panel.child(
            div()
                .text_xs()
                .child(format!("Папка для копии · {}", preview.folder())),
        );
        let size = PAGE_BYTES;
        let pages = preview.text.len().div_ceil(size).max(1);
        let page = self.page.min(pages - 1);
        let text = if preview.text.is_empty() {
            "Пустая заметка".into()
        } else {
            preview_page(&preview.text, page).to_owned()
        };
        panel = panel.child(
            div()
                .id(("recovery-text", page))
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(&self.text_scroll)
                .rounded_sm()
                .p_2()
                .bg(d.panel_active())
                .font_family(crate::fonts::mono())
                .child(text),
        );
        if pages > 1 {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .when(page > 0, |r| {
                        r.child(button(1, "←".into(), Action::Page(page - 1)))
                    })
                    .child(format!("{} / {pages}", page + 1))
                    .when(page + 1 < pages, |r| {
                        r.child(button(2, "→".into(), Action::Page(page + 1)))
                    }),
            );
        }
        if T::TRASH {
            if preview.original_folder() {
                panel = panel
                    .child(
                        div()
                            .text_xs()
                            .child("Если путь занят, восстановление создаст копию."),
                    )
                    .child(button(3, "Восстановить из корзины".into(), Action::Restore).bg(hover));
            } else {
                panel =
                    panel.child(div().text_xs().child(
                        "Исходная папка недоступна. Копия будет создана в корне хранилища.",
                    ));
            }
            panel = panel.child(button(
                4,
                "Создать копию и оставить в корзине".into(),
                Action::Copy,
            ));
        } else {
            panel =
                panel.child(button(3, "Восстановить в копию".into(), Action::Restore).bg(hover));
        }
        panel
    }
}

fn preview_page(text: &str, page: usize) -> &str {
    let start = text.floor_char_boundary(page * PAGE_BYTES);
    let end = text.floor_char_boundary(((page + 1) * PAGE_BYTES).min(text.len()));
    &text[start..end]
}
