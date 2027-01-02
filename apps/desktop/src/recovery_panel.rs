type RecoveryTask<T> = Task<Option<(vault::Result<(String, Option<Note>)>, T)>>;

use super::*;
mod find;
mod mcp;
mod notice;
pub(crate) use mcp::RecoverySession;
pub(super) use notice::DraftNotice;
use std::ops::Deref;

pub(super) trait Entry:
    Clone + Into<vault::RecoveryVersion> + Send + Sync + 'static
{
    const TRASH: bool;
    fn scan(v: &Vault, cancel: impl Fn() -> bool) -> vault::Result<vault::RecoveryListing<Self>>;
    fn disk_states(
        _: &Vault,
        _: &[Self],
        _: impl Fn() -> bool,
    ) -> vault::Result<Vec<vault::DraftDiskState>> {
        Ok(Vec::new())
    }
    fn path(&self) -> &str;
    fn same(&self, other: &Self) -> bool;
    fn list(d: &mut Desk) -> Option<&mut List<Self>>;
    fn restore(
        &self,
        v: &mut Vault,
        preview: &vault::RecoveryPreview,
        cleanup: &std::sync::OnceLock<bool>,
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
    fn disk_states(
        v: &Vault,
        rows: &[Self],
        cancel: impl Fn() -> bool,
    ) -> vault::Result<Vec<vault::DraftDiskState>> {
        v.draft_disk_states(rows, cancel)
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
        _cleanup: &std::sync::OnceLock<bool>,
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
        cleanup: &std::sync::OnceLock<bool>,
    ) -> vault::Result<(String, Option<Note>)> {
        if !preview.original_folder() {
            return Err("Исходная папка недоступна".into());
        }
        let (note, removed) = v.undelete_preview_report(self, preview)?;
        let _ = cleanup.set(removed);
        Ok(note)
    }
}

fn version_label(
    version: &vault::RecoveryVersion,
    state: Option<&vault::DraftDiskState>,
    lang: vault::UiLanguage,
) -> String {
    use vault::DraftDiskState::*;
    let label = version.label_in(lang);
    let status = match state {
        Some(Same) => lang.text("Совпадает", "Same as disk"),
        Some(Different) => lang.text("Отличается", "Different"),
        Some(NotIndexed) => lang.text("Нет в индексе", "Not indexed"),
        Some(Unavailable) => lang.text("Файл недоступен", "File unavailable"),
        None => return label,
    };
    format!("{status} · {label}")
}

const PAGE_BYTES: usize = 8192;

pub(super) struct List<T> {
    cursor: usize,
    preview_focus: FocusHandle,
    find: Option<find::Find>,
    text_scroll: ScrollHandle,
    items: Arc<Vec<T>>,
    paths: Arc<Vec<String>>,
    all: Arc<Vec<usize>>,
    disk: Arc<Vec<vault::DraftDiskState>>,
    review: Arc<Vec<usize>>,
    review_only: bool,
    query: Option<String>,
    filtering: Option<Arc<()>>,
    anchor: Option<T>,
    anchor_index: Option<usize>,
    matches: Arc<Vec<usize>>,
    input: Entity<InputState>,
    _subscription: Subscription,
    destination: Entity<InputState>,
    _destination_events: Subscription,
    copy_error: Option<String>,
    loading: Option<Arc<()>>,
    error: Option<String>,
    skipped: usize,
    replacement_scan: Option<Arc<()>>,
    replacement_dirs: Vec<String>,
    replacement_skipped: usize,
    replacement_index: usize,
    selected: Option<usize>,
    stamp: Arc<()>,
    loaded: Option<vault::Result<Arc<vault::RecoveryPreview>>>,
    reveal_change: std::cell::Cell<bool>,
    writing: bool,
    saved: Option<String>,
    trash_removed: Option<bool>,
    page: usize,
    scroll: UniformListScrollHandle,
}
impl<T> Deref for List<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.items
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewCopy {
    Match(usize, usize),
    Version,
    Page(usize),
}

impl PreviewCopy {
    fn source(self) -> &'static str {
        match self {
            Self::Match(..) => "match",
            Self::Version => "version",
            Self::Page(_) => "page",
        }
    }

    fn label(self, lang: vault::UiLanguage) -> &'static str {
        match self {
            Self::Match(..) => lang.text("Копировать совпадение", "Copy match"),
            Self::Version => lang.text("Копировать весь текст", "Copy full text"),
            Self::Page(_) => lang.text("Копировать страницу", "Copy page"),
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    ReviewOnly(bool),
    FirstDifference,
    Replacement(usize),
    RevealReplacement(usize),
    Find,
    CloseFind,
    Case,
    Match(bool),
    Clipboard(PreviewCopy),
    Show(Option<usize>),
    Page(usize),
    Restore,
    Copy,
    CopyAs,
    RestoreAs,
}

impl Action {
    fn custom_path(self) -> bool {
        matches!(self, Self::CopyAs | Self::RestoreAs)
    }

    fn writes(self) -> bool {
        matches!(self, Self::Copy | Self::Restore) || self.custom_path()
    }
}
#[derive(Clone, Default)]
pub(super) struct Receipt {
    pub(super) result: std::rc::Rc<std::cell::OnceCell<vault::Result<String>>>,
    trash_removed: Arc<std::sync::OnceLock<bool>>,
    archived: bool,
    batch_trash: bool,
    batch_media: bool,
}

fn cleanup_warning(lang: vault::UiLanguage) -> &'static str {
    lang.text(
        "Файл восстановлен. Удаление записи корзины не подтверждено. Обновите список.",
        "File restored. Trash cleanup could not be confirmed. Refresh the list.",
    )
}
pub(crate) enum ArchiveTarget {
    ReviewedDocument(Option<String>),
    Numbered,
    OriginalAttachment,
    Exact(String),
}

impl ArchiveTarget {
    pub(crate) fn restore(
        self,
        v: &mut Vault,
        preview: &vault::RecoveryPreview,
    ) -> vault::Result<(String, Option<Note>)> {
        let saved = match self {
            Self::ReviewedDocument(path) => {
                v.recover_structured_copy(preview, path.as_deref(), true)
            }
            Self::Numbered => v.recover_preview_copy(preview),
            Self::OriginalAttachment => v.restore_attachment(preview),
            Self::Exact(path) => v.recover_preview_copy_as(preview, &path),
        };
        saved.map(|name| (name, None))
    }
}

#[derive(Clone, Copy)]
enum WriteKind {
    Recovery,
    Duplicate,
    Archive,
    ArchiveFiles,
    TrashNotes,
    TrashFolder,
}
pub(super) struct PendingRecovery {
    pub(super) base: Arc<Vault>,
    pub(super) trash: Option<Arc<vault::TreeTrashPlan>>,
}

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
    ) -> vault::Result<RecoveryTask<T>> {
        self.start_file_write(WriteKind::Recovery, None, operation, cx)
    }

    pub(super) fn start_batch_trash(
        &mut self,
        plan: Arc<vault::TreeTrashPlan>,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.start_file_write(
            if plan.is_folder() {
                WriteKind::TrashFolder
            } else if plan.entries().any(|(_, _, _, media)| media) {
                WriteKind::ArchiveFiles
            } else {
                WriteKind::TrashNotes
            },
            Some(plan.clone()),
            move |v| (plan.commit(v).map(|count| (count.to_string(), None)), ()),
            cx,
        )?
        .detach();
        Ok(())
    }

    pub(super) fn start_attachment_write(
        &mut self,
        duplicate: bool,
        operation: impl FnOnce(&mut Vault) -> vault::Result<String> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> vault::Result<RecoveryJob> {
        let kind = if duplicate {
            WriteKind::Duplicate
        } else {
            WriteKind::Archive
        };
        let job = self.start_file_write(
            kind,
            None,
            move |v| (operation(v).map(|p| (p, None)), ()),
            cx,
        )?;
        Ok(cx.spawn(async move |_, _| job.await.map(|(result, ())| result)))
    }

    fn start_file_write<T: Send + 'static>(
        &mut self,
        kind: WriteKind,
        trash: Option<Arc<vault::TreeTrashPlan>>,
        operation: impl FnOnce(&mut Vault) -> (vault::Result<(String, Option<Note>)>, T)
        + Send
        + 'static,
        cx: &mut Context<Self>,
    ) -> vault::Result<RecoveryTask<T>> {
        self.check_recovery_write()?;
        let base = self.v.clone();
        let session = self.vault_session.clone();
        let receipt = self.recovery_receipt.take();
        self.pending_recoveries.push(PendingRecovery {
            base: base.clone(),
            trash,
        });
        let lang = self.appearance.language;
        self.status = match kind {
            WriteKind::Recovery => lang.text(
                "Проверяем и восстанавливаем файл…",
                "Checking and restoring file…",
            ),
            WriteKind::TrashNotes => {
                lang.text("Переносим заметки в корзину…", "Moving notes to trash…")
            }
            WriteKind::TrashFolder => {
                lang.text("Переносим папку в корзину…", "Moving folder to trash…")
            }
            WriteKind::ArchiveFiles => lang.text(
                "Сохраняем резервные копии файлов…",
                "Archiving selected files…",
            ),
            WriteKind::Duplicate => lang.text("Создаём копию…", "Creating a copy…"),
            WriteKind::Archive => lang.text("Сохраняем вложение в архив…", "Archiving attachment…"),
        }
        .into();
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let mut next = (*base).clone();
            let (result, payload) = operation(&mut next);
            (base, next, result, payload)
        });
        Ok(cx.spawn(async move |this, cx| {
            let (base, next, mut result, payload) = job.await;
            let current = this.update(cx, |d, cx| {
                d.pending_recoveries
                    .retain(|job| !Arc::ptr_eq(&job.base, &base));
                if !Arc::ptr_eq(&session, &d.vault_session) {
                    return false;
                }
                if let Ok((path, note)) = &mut result {
                    if Arc::ptr_eq(&base, &d.v) {
                        d.v = Arc::new(next);
                        d.refresh_visible_graphs(cx);
                        if matches!(kind, WriteKind::Duplicate)
                            && path.ends_with('/')
                            && d.left
                            && d.term.is_empty()
                            && !d.bookmarks
                            && d.selection.files.is_empty()
                            && d.v
                                .expand_explorer_path(
                                    path,
                                    &mut d.collapsed,
                                    d.workspace.show_other_files,
                                )
                                .is_ok()
                        {
                            d.selection.revealed_folder = Some(path.clone());
                            d.tree_cursor = Some(path.clone());
                            d.keep_manual_tree_position();
                            d.refresh_at(d.v.clone(), Some(path.clone()), cx);
                        } else {
                            d.refresh(cx);
                        }
                    } else {
                        // Let the watcher merge the copy into the newer index.
                        *note = None;
                    }
                } else if matches!(
                    kind,
                    WriteKind::ArchiveFiles | WriteKind::TrashNotes | WriteKind::TrashFolder
                ) && Arc::ptr_eq(&base, &d.v)
                {
                    // A late conflict may leave a prefix already in the trash.
                    d.v = Arc::new(next);
                    d.refresh_visible_graphs(cx);
                    d.refresh(cx);
                }
                let cleanup_pending = receipt
                    .as_ref()
                    .is_some_and(|r| r.trash_removed.get() == Some(&false));
                if let Some(receipt) = receipt {
                    let _ = receipt.result.set(
                        result
                            .as_ref()
                            .map(|(path, _)| path.clone())
                            .map_err(Clone::clone),
                    );
                }
                d.status = match &result {
                    Ok((path, _)) => {
                        let lang = d.appearance.language;
                        let label = match kind {
                            WriteKind::Recovery if cleanup_pending => cleanup_warning(lang),
                            WriteKind::Recovery => lang.text("Восстановлено", "Recovered"),
                            WriteKind::TrashNotes => {
                                lang.text("Заметок в корзине", "Notes moved to trash")
                            }
                            WriteKind::TrashFolder => {
                                lang.text("Объектов перенесено в корзину", "Items moved to trash")
                            }
                            WriteKind::ArchiveFiles => lang.text(
                                "Удалено файлов с резервной копией",
                                "Files archived and removed",
                            ),
                            WriteKind::Duplicate => lang.text("Создана копия", "Duplicate created"),
                            WriteKind::Archive => lang.text(
                                "Вложение в архиве восстановления",
                                "Attachment in File recovery",
                            ),
                        };
                        format!("{label} · {path}")
                    }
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
        lang: vault::UiLanguage,
        v: Arc<Vault>,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Self {
        // Reuse the field only on a refresh of this panel in the same vault.
        // Keep its selection and undo history, but never carry over preview bytes.
        let review_only = previous.as_ref().is_some_and(|l| l.review_only);
        let (input, subscription, anchor) = if let Some(old) = previous {
            let anchor = old.current().cloned().or(old.anchor);
            (old.input, old._subscription, anchor)
        } else {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(lang.text("Фильтр по имени или пути", "Filter by name or path"))
            });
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
        let destination = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(lang.text("Папка/Заметка.md", "Folder/Note.md"))
                .validate(|value, _| {
                    value.chars().count() <= 4096 && !value.chars().any(char::is_control)
                })
        });
        let destination_events = cx.subscribe(
            &destination,
            |d, field, event: &gpui_component::input::InputEvent, cx| {
                if matches!(event, gpui_component::input::InputEvent::Change)
                    && let Some(list) = T::list(d)
                        .filter(|l| l.destination == field && !l.writing && l.saved.is_none())
                {
                    list.copy_error = None;
                    cx.notify();
                }
            },
        );
        input.update(cx, |field, cx| field.focus(w, cx));
        let replacement_scan = (!T::TRASH).then(|| Arc::new(()));
        if let Some(owner) = &replacement_scan {
            let weak = Arc::downgrade(owner);
            let cancel = weak.clone();
            let vault = v.clone();
            let job = cx
                .background_executor()
                .spawn(async move { vault.replacement_directories(|| cancel.strong_count() == 0) });
            cx.spawn(async move |this, cx| {
                let (dirs, skipped) = job.await;
                let _ = this.update(cx, |d, cx| {
                    let Some(list) = T::list(d).filter(|l| {
                        l.replacement_scan
                            .as_ref()
                            .is_some_and(|id| weak.ptr_eq(&Arc::downgrade(id)))
                    }) else {
                        return;
                    };
                    list.replacement_scan = None;
                    list.replacement_dirs = dirs;
                    list.replacement_skipped = skipped;
                    cx.notify();
                });
            })
            .detach();
        }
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
            Some(rows.and_then(|listing| {
                let items = listing.entries;
                let disk = T::disk_states(&v, &items, cancelled)?;
                let review = disk
                    .iter()
                    .enumerate()
                    .filter_map(|(i, state)| (*state != vault::DraftDiskState::Same).then_some(i))
                    .collect::<Vec<_>>();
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
                Ok((items, paths, all, index, listing.skipped, disk, review))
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
                    Ok((rows, paths, all, index, skipped, disk, review)) => {
                        list.disk = Arc::new(disk);
                        list.review = Arc::new(review);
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
            find: None,
            text_scroll: Default::default(),
            items: Default::default(),
            paths: Default::default(),
            all: Default::default(),
            disk: Default::default(),
            review: Default::default(),
            review_only,
            query: None,
            filtering: None,
            anchor,
            anchor_index: None,
            matches: Default::default(),
            input,
            _subscription: subscription,
            destination,
            _destination_events: destination_events,
            copy_error: None,
            loading: Some(owner),
            error: None,
            skipped: 0,
            replacement_scan,
            replacement_dirs: Vec::new(),
            replacement_skipped: 0,
            replacement_index: 0,
            selected: None,
            stamp: Arc::new(()),
            loaded: None,
            reveal_change: Default::default(),
            writing: false,
            saved: None,
            trash_removed: None,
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
        let candidates = if self.review_only {
            self.review.clone()
        } else {
            self.all.clone()
        };
        if query.is_empty() || candidates.is_empty() {
            self.set_matches(candidates);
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
            for (position, &i) in candidates.iter().enumerate() {
                let path = &paths[i];
                if position % 128 == 0 && cancel.strong_count() == 0 {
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

    fn clipboard_choices(&self, cx: &App) -> Vec<(PreviewCopy, &str)> {
        if self.selected.is_none()
            || self.writing
            || self.saved.is_some()
            || self.finding_ime(cx)
            || self.destination.read(cx).is_composing()
            || self.input.read(cx).is_composing()
        {
            return vec![];
        }
        let Some(Ok(preview)) = &self.loaded else {
            return vec![];
        };
        let text = preview.text.as_str();
        if text.is_empty() {
            return vec![];
        }
        let mut choices = vec![(PreviewCopy::Version, text)];
        if text.len() > PAGE_BYTES && self.page < text.len().div_ceil(PAGE_BYTES) {
            choices.push((PreviewCopy::Page(self.page), preview_page(text, self.page)));
        }
        if let Some(range) = self
            .find
            .as_ref()
            .and_then(|f| f.visible_match(text, self.page))
        {
            choices.push((PreviewCopy::Match(range.start, range.end), &text[range]));
        }
        choices
    }

    fn copy_preview_text(&self, target: PreviewCopy, cx: &mut Context<Desk>) -> Option<usize> {
        let (_, text) = self
            .clipboard_choices(cx)
            .into_iter()
            .find(|(t, _)| *t == target)?;
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        Some(text.len())
    }

    pub(super) fn focused(&self, w: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(w)
            || self.destination.read(cx).focus_handle(cx).is_focused(w)
            || self.preview_focus.is_focused(w)
            || self
                .find
                .as_ref()
                .is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(w))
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
        let m = e.keystroke.modifiers;
        let shortcut = crate::hotkeys::chord(&e.keystroke);
        let finding = list
            .find
            .as_ref()
            .is_some_and(|f| f.input.read(cx).focus_handle(cx).is_focused(w));
        if list.finding_ime(cx) {
            return true;
        }
        if list.loaded.as_ref().is_some_and(Result::is_ok)
            && !list.writing
            && list.saved.is_none()
            && !list.destination.read(cx).is_composing()
        {
            let action = match e.keystroke.key.as_str() {
                _ if shortcut.as_deref() == Some("Ctrl+F") => Some(Action::Find),
                "escape"
                    if list.find.is_some()
                        && (finding || list.preview_focus.is_focused(w))
                        && m == Modifiers::default() =>
                {
                    Some(Action::CloseFind)
                }
                "enter" | "f3"
                    if list.find.is_some()
                        && (finding || list.preview_focus.is_focused(w))
                        && !m.alt
                        && !m.control
                        && !m.platform =>
                {
                    Some(Action::Match(m.shift))
                }
                _ => None,
            };
            if let Some(action) = action {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    let stamp = list.stamp.clone();
                    Self::act(d, &stamp, action, w, cx);
                }
                return true;
            }
        }
        if finding {
            return true;
        }
        if list.preview_focus.is_focused(w)
            && list.selected.is_some()
            && matches!(shortcut.as_deref(), Some("Ctrl+C" | "Ctrl+Shift+C"))
            && !list.input.read(cx).focus_handle(cx).is_focused(w)
            && !list.destination.read(cx).focus_handle(cx).is_focused(w)
        {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                let stamp = list.stamp.clone();
                let target = if m.shift {
                    PreviewCopy::Page(list.page)
                } else {
                    PreviewCopy::Version
                };
                Self::act(d, &stamp, Action::Clipboard(target), w, cx);
            }
            return true;
        }
        // Leave text editing shortcuts and IME preedit to the input. Never
        // dispatch them to the note underneath the recovery panel.
        if list.input.read(cx).is_composing() || e.keystroke.modifiers != Modifiers::default() {
            return true;
        }
        if list.destination.read(cx).focus_handle(cx).is_focused(w) {
            if e.keystroke.key == "escape" && !list.destination.read(cx).is_composing() {
                cx.stop_propagation();
                w.prevent_default();
                if !e.is_held {
                    list.preview_focus.focus(w, cx);
                }
            }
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
        let target = if T::TRASH { "Recycle.md" } else { "Lost.md" };
        // A background checkpoint may be newer than the missing note.
        let i = list
            .matches
            .iter()
            .copied()
            .find(|&i| list.items[i].path() == target)
            .expect("Expected recovery entry missing from results");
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
        if action.writes() && d.wait_for_recovery(cx) {
            return;
        }
        let lang = d.appearance.language;
        let Some(list) = T::list(d).filter(|l| Arc::ptr_eq(stamp, &l.stamp)) else {
            return;
        };
        cx.notify();
        if list.finding_ime(cx) {
            return;
        }
        match action {
            Action::ReviewOnly(enabled) => {
                if T::TRASH
                    || list.selected.is_some()
                    || list.input.read(cx).is_composing()
                    || list.loading.is_some()
                    || list.error.is_some()
                    || enabled == list.review_only
                {
                    return;
                }
                list.review_only = enabled;
                list.query = None;
                list.filter(cx);
            }
            Action::Replacement(index) => {
                if list.selected.is_none() && index < list.replacement_dirs.len() {
                    list.replacement_index = index;
                }
            }
            Action::RevealReplacement(index) => {
                if list.selected.is_some() || index != list.replacement_index {
                    return;
                }
                let Some(dir) = list.replacement_dirs.get(index).cloned() else {
                    return;
                };
                match d.v.replacement_directory(&dir) {
                    Ok(path) => cx.reveal_path(&path),
                    Err(error) => d.status = error,
                }
            }
            Action::Find | Action::Case | Action::Match(_) | Action::CloseFind => {
                if list.writing
                    || list.saved.is_some()
                    || list.destination.read(cx).is_composing()
                    || !list.loaded.as_ref().is_some_and(Result::is_ok)
                {
                    return;
                }
                match action {
                    Action::Find => list.open_find(lang, w, cx),
                    Action::Case => list.toggle_case(cx),
                    Action::Match(back) => list.step_match(back),
                    _ => {
                        list.find = None;
                        list.preview_focus.focus(w, cx);
                    }
                }
            }
            Action::Show(index) => {
                list.find = None;
                if index.is_none() && T::TRASH && list.saved.is_some() {
                    d.action(Cmd::Trash, w, cx);
                    return;
                }
                list.stamp = Arc::new(());
                list.selected = index;
                list.copy_error = None;
                list.destination.update(cx, |q, cx| q.set_value("", w, cx));
                list.loaded = None;
                list.reveal_change.set(false);
                list.writing = false;
                list.saved = None;
                list.trash_removed = None;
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
                    .spawn(async move { v.preview_recovery_with_disk(&version) });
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
            Action::Clipboard(target) => {
                if list.copy_preview_text(target, cx).is_some() {
                    d.status = d
                        .appearance
                        .language
                        .text("Текст скопирован", "Text copied")
                        .into();
                }
            }
            Action::FirstDifference => {
                if list.writing || list.saved.is_some() || list.destination.read(cx).is_composing()
                {
                    return;
                }
                let Some(Ok(p)) = &list.loaded else { return };
                let Some(at) = p.comparison.as_ref().and_then(|c| c.first_byte) else {
                    return;
                };
                list.find = None;
                list.page = if at == p.text.len() {
                    at.saturating_sub(1) / PAGE_BYTES
                } else {
                    (p.text.ceil_char_boundary(at + 1) - 1) / PAGE_BYTES
                };
                list.text_scroll = Default::default();
                list.reveal_change.set(true);
                list.preview_focus.focus(w, cx);
            }
            Action::Page(page) => {
                if page != list.page {
                    list.text_scroll = Default::default();
                    list.page = page;
                }
                list.preview_focus.focus(w, cx);
            }
            Action::Restore | Action::Copy | Action::CopyAs | Action::RestoreAs => {
                if list.writing || list.saved.is_some() {
                    return;
                }
                let Some(Ok(preview)) = list.loaded.as_ref().cloned() else {
                    return;
                };
                let Some(entry) = list.selected.and_then(|i| list.get(i)).cloned() else {
                    return;
                };
                let destination = list.destination.read(cx).value().to_string();
                let custom = action.custom_path();
                if matches!(action, Action::RestoreAs) && !T::TRASH {
                    return;
                }
                if list.destination.read(cx).is_composing()
                    || (custom && destination.is_empty())
                    || (!custom && !destination.is_empty())
                {
                    return;
                }
                list.preview_focus.focus(w, cx);
                list.find = None;
                list.stamp = Arc::new(());
                let token = Arc::downgrade(&list.stamp);
                // Keep cleanup visible in the global write result even if the
                // user leaves the panel before the background operation ends.
                let local_receipt = T::TRASH
                    && matches!(action, Action::Restore | Action::RestoreAs)
                    && d.recovery_receipt.is_none();
                if local_receipt {
                    d.recovery_receipt = Some(Receipt::default());
                }
                let cleanup = d
                    .recovery_receipt
                    .as_ref()
                    .map(|r| r.trash_removed.clone())
                    .unwrap_or_default();
                let worker_cleanup = cleanup.clone();
                let job = d.start_recovery(
                    move |v| match action {
                        Action::Copy => v.recover_note_copy_prepared(&preview),
                        Action::CopyAs => v.recover_note_copy_as(&preview, &destination),
                        Action::RestoreAs => {
                            let (note, removed) = v.undelete_preview_as(&preview, &destination)?;
                            let _ = worker_cleanup.set(removed);
                            Ok(note)
                        }
                        _ => entry.restore(v, &preview, &worker_cleanup),
                    },
                    cx,
                );
                let job = match job {
                    Ok(job) => job,
                    Err(e) => {
                        if local_receipt {
                            d.recovery_receipt = None;
                        }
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
                                Err(e) if action.custom_path() => list.copy_error = Some(e),
                                Err(e) => list.loaded = Some(Err(e)),
                                Ok((path, note)) => {
                                    list.saved = Some(path.clone());
                                    list.trash_removed = cleanup.get().copied();
                                    if list.trash_removed == Some(false) {
                                        d.status = format!(
                                            "{} · {path}",
                                            cleanup_warning(d.appearance.language)
                                        );
                                        return;
                                    }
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
        let lang = d.appearance.language;
        let destination = self.destination.read(cx).value().to_string();
        let hover = d.chrome_hover();
        let active = d.panel_active();
        let muted = d.muted_text();
        let accent = d.accent();
        let button = |id: usize, label: String, action: Action| {
            let stamp = self.stamp.clone();
            let expected = action.custom_path().then(|| destination.clone());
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
                .on_click(cx.listener(move |d, _, w, cx| {
                    if let Some(path) = &expected
                        && !T::list(d).is_some_and(|l| {
                            l.destination.read(cx).value().as_ref() == path.as_str()
                        })
                    {
                        return;
                    }
                    Self::act(d, &stamp, action, w, cx)
                }))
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
                (
                    lang.text("Корзина", "Trash"),
                    lang.text("Корзина пуста", "Trash is empty"),
                    Cmd::Trash,
                )
            } else {
                (
                    lang.text("Черновики", "Drafts"),
                    lang.text("Нет черновиков", "No drafts"),
                    Cmd::Drafts,
                )
            };
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(d.btn(61001, lang.text("Обновить", "Refresh").into(), reload, cx))
                    .child(d.btn(61002, "×".into(), Cmd::Cancel, cx)),
            );
            if let Some(dir) = self.replacement_dirs.get(self.replacement_index) {
                let i = self.replacement_index;
                let count = self.replacement_dirs.len();
                let mut nav = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(format!("{} / {}", i + 1, count));
                if i > 0 {
                    nav = nav.child(button(62010, "‹".into(), Action::Replacement(i - 1)));
                }
                if i + 1 < count {
                    nav = nav.child(button(62011, "›".into(), Action::Replacement(i + 1)));
                }
                let hint = match vault::StagingKind::from_path(dir) {
                    Some(vault::StagingKind::Replace) => lang.text(
                        "Возможная замена файла. У старой версии исходное имя, у новой .prepared.",
                        "Possible file replacement. The old version keeps its name, the new one uses .prepared."),
                    Some(vault::StagingKind::Exchange) => lang.text(
                        "Обмен файлами мог прерваться. Сравните одноимённые файлы в этой папке и в родительской. В любой из них может быть последняя правка.",
                        "A file exchange may have stopped. Compare the same file name here and in the parent folder. Either copy may contain the latest edit."),
                    Some(vault::StagingKind::Trash) => lang.text(
                        "Возможно, удаление прервалось. Сверьте файл с корзиной и архивом вложений.",
                        "Removal may have stopped. Compare the file with Trash and the attachment archive."),
                    Some(vault::StagingKind::Copy) => lang.text(
                        "Возможная неполная копия папки. Сверьте состав и содержимое с оригиналами.",
                        "Possible incomplete folder copy. Compare the contents with the originals."),
                    None => lang.text("Неизвестная папка", "Unknown folder"),
                };
                panel = panel
                    .child(div().text_sm().child(hint))
                    .child(div().text_xs().text_color(muted).child(lang.text(
                        "Содержимое не проверено. Дождитесь окончания операций с файлами.",
                        "Contents unverified. Wait for file operations to finish.",
                    )))
                    .child(div().text_xs().text_color(muted).child(dir.clone()))
                    .child(nav.child(button(
                        62012,
                        lang.text("Показать папку", "Reveal folder").into(),
                        Action::RevealReplacement(i),
                    )));
            }
            if self.replacement_skipped > 0 {
                panel = panel.child(div().text_xs().child(format!(
                    "{} · {}",
                    lang.text(
                        "Не проверено папок при поиске копий",
                        "Folders skipped in backup search"
                    ),
                    self.replacement_skipped
                )));
            }
            panel = panel.child(Input::new(&self.input));
            if let Some(e) = &self.error {
                return panel.child(e.clone());
            }
            if self.loading.is_some() {
                return panel.child(lang.text("Загрузка версий…", "Loading versions…"));
            }
            if self.skipped > 0 {
                panel = panel.child(div().text_sm().child(format!(
                    "{} · {}. {}",
                    lang.text("Пропущено записей", "Skipped entries"),
                    self.skipped,
                    lang.text(
                        "Не удалось прочитать или проверить данные. Файлы оставлены на месте.",
                        "Could not read or verify these entries. Files were left in place."
                    )
                )));
                if self.is_empty() {
                    return panel;
                }
            }
            if self.is_empty() {
                return panel.child(empty);
            }
            if !T::TRASH {
                let label = if self.review_only {
                    format!(
                        "{} · {}",
                        lang.text("Показать все", "Show all"),
                        self.all.len()
                    )
                } else {
                    format!(
                        "{} · {}",
                        lang.text("Только для проверки", "Only drafts to review"),
                        self.review.len()
                    )
                };
                panel = panel.child(button(62013, label, Action::ReviewOnly(!self.review_only)));
            }
            if self.filtering.is_some() {
                return panel.child(lang.text("Поиск по пути…", "Filtering paths…"));
            }
            if self.matches.is_empty() {
                return panel.child(lang.text("Нет совпадений", "No matches"));
            }
            let items = self.items.clone();
            let indices = self.matches.clone();
            let disk = self.disk.clone();
            let stamp = self.stamp.clone();
            panel = panel.child(div().text_xs().text_color(muted).child(format!(
                "{} {} / {} · ↑ ↓ · Enter",
                lang.text("Версий", "Versions"),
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
                            let label = version_label(&v, disk.get(i), lang);
                            Some(
                                div()
                                    .id(("recovery-entry", i))
                                    .role(Role::Button)
                                    .aria_label(format!("{} · {}", path, label))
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
                                        div().truncate().text_xs().text_color(muted).child(label),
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
            .child(button(
                0,
                lang.text("← К списку · Esc", "← Back to list · Esc").into(),
                Action::Show(None),
            ))
            .child(div().text_color(accent).child(version.path().to_owned()))
            .child(
                div()
                    .text_xs()
                    .child(version_label(&version, self.disk.get(i), lang)),
            );
        if self.writing {
            return panel.child(lang.text("Восстановление файла…", "Recovering file…"));
        }
        if let Some(path) = &self.saved {
            panel = panel.child(format!(
                "{} · {path}",
                lang.text("Восстановлено", "Recovered")
            ));
            if self.trash_removed == Some(false) {
                panel = panel.child(cleanup_warning(lang));
            }
            if d.v.contains_note(path) {
                panel = panel.child(d.btn(
                    61004,
                    lang.text("Открыть файл", "Open file").into(),
                    Cmd::Open(path.clone()),
                    cx,
                ));
            }
            return panel;
        }
        let preview = match &self.loaded {
            None => return panel.child(lang.text("Открываем версию…", "Opening version…")),
            Some(Err(e)) => {
                return panel.child(e.clone()).child(d.btn(
                    61003,
                    lang.text("Обновить список", "Refresh list").into(),
                    if T::TRASH { Cmd::Trash } else { Cmd::Drafts },
                    cx,
                ));
            }
            Some(Ok(p)) => p,
        };
        if destination.is_empty() {
            panel = panel.child(div().text_xs().child(format!(
                "{} · {}", lang.text("Папка для копии", "Copy folder"),
                preview.folder_path().unwrap_or(lang.text("Корень хранилища", "Vault root"))
            )));
        }
        if let Some(c) = &preview.comparison {
            if c.draft_format != c.disk_format {
                panel = panel.child(div().text_xs().child(format!(
                    "{} {} · {} {}",
                    lang.text("Диск", "Disk"),
                    c.disk_format,
                    lang.text("Черновик", "Draft"),
                    c.draft_format
                )));
            }
            if let Some(line) = c.first_line {
                panel = panel.child(button(
                    62014,
                    format!(
                        "{} · {line}",
                        lang.text("Первое отличие, строка", "First difference, line")
                    ),
                    Action::FirstDifference,
                ));
            } else {
                panel = panel.child(div().text_xs().child(if c.same_bytes {
                    lang.text("Сейчас совпадает с диском", "Now identical to disk")
                } else {
                    lang.text("Различается только формат", "Only formatting differs")
                }));
            }
        }
        let size = PAGE_BYTES;
        let pages = preview.text.len().div_ceil(size).max(1);
        let page = self.page.min(pages - 1);
        panel = panel.child(self.find_bar(d, cx));
        let text = if preview.text.is_empty() {
            div().child(lang.text("Пустая заметка", "Empty note"))
        } else {
            self.highlighted_preview(&preview.text, page, accent)
        };
        let stamp = self.stamp.clone();
        panel = panel.child(
            div()
                .id(("recovery-text", page))
                .on_click(cx.listener(move |d, _, w, cx| {
                    if let Some(list) = T::list(d)
                        && Arc::ptr_eq(&list.stamp, &stamp)
                        && list.page == page
                        && !list.destination.read(cx).is_composing()
                        && !list.finding_ime(cx)
                    {
                        list.preview_focus.focus(w, cx);
                        cx.notify();
                    }
                }))
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(&self.text_scroll)
                .rounded_sm()
                .p_2()
                .bg(d.panel_active())
                .map(crate::fonts::code_style)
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

        let choices = self.clipboard_choices(cx);
        if !choices.is_empty() {
            let mut tools = div().flex().flex_wrap().items_center().gap_1();
            for (i, (target, _)) in choices.into_iter().enumerate() {
                let shortcut = match target {
                    PreviewCopy::Match(..) => "",
                    PreviewCopy::Version => {
                        if cfg!(target_os = "macos") {
                            "⌘C"
                        } else {
                            "Ctrl+C"
                        }
                    }
                    PreviewCopy::Page(_) => {
                        if cfg!(target_os = "macos") {
                            "⇧⌘C"
                        } else {
                            "Ctrl+Shift+C"
                        }
                    }
                };
                let label = target.label(lang);
                let tip = if shortcut.is_empty() {
                    label.to_owned()
                } else {
                    format!("{label} · {shortcut}")
                };
                tools = tools.child(
                    button(6 + i, label.into(), Action::Clipboard(target)).tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    }),
                );
            }
            panel = panel.child(tools);
        }
        panel = panel
            .child(div().text_xs().child(if preview.directory() {
                lang.text(
                    "Новый путь папки (необязательно)",
                    "New folder path (optional)",
                )
            } else {
                lang.text(
                    "Новый путь .md в хранилище (необязательно)",
                    "New .md path in vault (optional)",
                )
            }))
            .child(Input::new(&self.destination));
        if !destination.is_empty() {
            if let Some(error) = &self.copy_error {
                panel = panel.child(div().text_xs().child(error.clone()));
            }
            if let Err(message) = d.v.validate_preview_copy(preview, &destination) {
                return panel.child(div().text_xs().child(message));
            }
            panel = panel.child(div().text_xs().child(lang.text(
                "Выберите свободное имя в существующей папке.",
                "Choose an unused name in an existing folder.",
            )));
            if T::TRASH {
                return panel
                    .child(
                        button(
                            5,
                            lang.text(
                                "Создать копию и оставить в корзине",
                                "Copy and keep in trash",
                            )
                            .into(),
                            Action::CopyAs,
                        )
                        .bg(hover),
                    )
                    .child(div().text_xs().child(lang.text(
                        "При восстановлении запись будет удалена из корзины после проверки файла.",
                        "Restoring removes the trash entry after the file is verified.",
                    )))
                    .child(button(
                        6,
                        lang.text("Восстановить по указанному пути", "Restore to this path")
                            .into(),
                        Action::RestoreAs,
                    ));
            }
            return panel.child(
                button(
                    5,
                    lang.text("Сохранить копию как…", "Save copy as…").into(),
                    Action::CopyAs,
                )
                .bg(hover),
            );
        }
        if T::TRASH {
            if preview.original_folder() {
                panel = panel
                    .child(div().text_xs().child(if preview.trash_copy_required() {
                        lang.text(
                            "Исходное имя недоступно. Будет создана копия с номером.",
                            "Original name unavailable. A numbered copy will be created.",
                        )
                    } else {
                        lang.text(
                            "Если путь занят, восстановление создаст копию.",
                            "If the path is taken, a copy will be created.",
                        )
                    }))
                    .child(
                        button(
                            3,
                            lang.text("Восстановить из корзины", "Restore from trash")
                                .into(),
                            Action::Restore,
                        )
                        .bg(hover),
                    );
            } else {
                panel =
                    panel.child(div().text_xs().child(
                        lang.text("Исходная папка недоступна. Укажите новый путь выше или создайте копию в корне хранилища.", "Original folder unavailable. Enter a new path above or create a copy in the vault root."),
                    ));
            }
            panel = panel.child(button(
                4,
                lang.text(
                    "Создать копию и оставить в корзине",
                    "Copy and keep in trash",
                )
                .into(),
                Action::Copy,
            ));
        } else {
            panel = panel.child(
                button(
                    3,
                    lang.text("Восстановить в копию", "Restore as a copy")
                        .into(),
                    Action::Restore,
                )
                .bg(hover),
            );
        }
        panel
    }
}

fn preview_page(text: &str, page: usize) -> &str {
    let start = text.floor_char_boundary(page * PAGE_BYTES);
    let end = text.floor_char_boundary(((page + 1) * PAGE_BYTES).min(text.len()));
    &text[start..end]
}
