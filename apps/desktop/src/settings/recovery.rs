use super::*;
use crate::recovery_panel::ArchiveTarget;

pub(super) enum ArchiveOpen {
    Search(String),
    Versions(String),
}

// Do not discard an active preview, import or shortcut capture in another window.
pub(super) fn show_archive(
    handle: AnyWindowHandle,
    session: &Arc<()>,
    request: ArchiveOpen,
    cx: &mut App,
) -> Result<(), &'static str> {
    handle
        .update(cx, |_, w, cx| {
            let view = Root::read(w, cx)
                .view()
                .clone()
                .downcast::<Preferences>()
                .map_err(|_| "Settings unavailable")?;
            w.activate_window();
            view.update(cx, |panel, cx| {
                if !Arc::ptr_eq(session, &panel.vault_session)
                    || panel.recovery.restoring
                    || panel.recovery.selected.is_some()
                    || panel.recovery.request.is_some()
                    || panel.capture.is_some()
                    || panel.transfer.is_some()
                    || panel.shortcut_import.is_some()
                    || panel.editor_import.is_some()
                    || panel.type_import.is_some()
                    || panel.appearance_import.is_some()
                    || panel.css_review.is_some()
                    || panel.css_pending.is_some()
                    || panel.query.read(cx).is_composing()
                    || panel
                        .fields
                        .iter()
                        .any(|field| field.read(cx).is_composing())
                {
                    return Err("Finish current settings operation first");
                }
                panel.select_page(13, w, cx);
                panel.recovery = Browser::default();
                let stamp = panel.recovery.generation.clone();
                let (path, action) = match request {
                    ArchiveOpen::Search(path) => (path, Action::Search),
                    ArchiveOpen::Versions(path) => (path.clone(), Action::Versions(path)),
                };
                panel.fields[14].update(cx, |input, cx| {
                    input.set_value(path, w, cx);
                    if matches!(action, Action::Search) {
                        input.focus(w, cx);
                    }
                });
                // The caller still holds Desk mutably during the window update.
                let target = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = target.update(cx, |s, cx| {
                        if s.page == 13 && Arc::ptr_eq(&stamp, &s.recovery.generation) {
                            s.browse_recovery(action, cx);
                        }
                    });
                });
                Ok(())
            })
        })
        .map_err(|_| "Settings unavailable")?
}

const LIMIT: usize = 10;
const CHUNK: usize = 8192;

#[derive(Default)]
pub(super) struct Browser {
    catalog: Option<Arc<vault::RecoveryCatalog>>,
    current_path: Option<String>,
    hits: Option<Vec<usize>>,
    filtering: Option<Arc<()>>,
    skipped: usize,
    generation: Arc<()>,
    selected: Option<String>,
    versions: Vec<vault::RecoveryVersion>,
    preview: Option<(usize, Arc<vault::RecoveryPreview>)>,
    changes: Option<(Option<usize>, vault::RecoveryChanges)>,
    changes_page: usize,
    field_page: usize,
    reviewed: bool,
    confirm_expiry: Option<vault::Retention>,
    path_page: usize,
    version_page: usize,
    text_page: usize,
    request: Option<Arc<()>>,
    message: String,
    saved: Option<String>,
    destination: Option<Entity<InputState>>,
    pub(super) restoring: bool,
}
#[derive(Clone)]
enum Action {
    AskExpiry(vault::Retention),
    SetExpiry(Option<vault::Retention>),
    Search,
    Previous(String),
    ClearPath,
    Exact,
    Versions(String),
    Preview(usize),
    Changes,
    DiskChanges,
    FullText,
    Fields(bool),
    ReviewFields,
    Restore,
    RestoreAttachment,
    ChoosePath,
    Automatic,
    RestoreAs(String),
    Copy,
    Back,
    Cancel,
    Page(usize),
}
enum Response {
    Paths(vault::RecoveryCatalog, Option<String>),
    Versions(String, vault::RecoveryListing<vault::RecoveryVersion>),
    Preview(usize, vault::RecoveryPreview),
    Changes(Option<usize>, vault::RecoveryChanges),
}

impl Browser {
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.destination
            .as_ref()
            .is_some_and(|field| field.read(cx).is_composing())
    }
}

impl Preferences {
    pub(super) fn recovery_destination_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let b = &self.recovery;
        let Some(field) = b
            .destination
            .as_ref()
            .filter(|f| f.read(cx).focus_handle(cx).is_focused(w))
        else {
            return false;
        };
        // Leave composition keys to the native input method.
        if b.composing(cx) {
            return true;
        }
        let k = &event.keystroke;
        let m = k.modifiers;
        let action = match k.key.as_str() {
            "escape" if !m.modified() => Action::Automatic,
            "enter"
                if crate::hotkeys::primary(m)
                    && !(m.platform && m.control)
                    && !m.alt
                    && !m.shift
                    && !m.function =>
            {
                Action::RestoreAs(field.read(cx).value().to_string())
            }
            _ => return false,
        };
        cx.stop_propagation();
        w.prevent_default();
        if !event.is_held {
            self.browse_recovery(action, cx);
        }
        true
    }

    pub(super) fn filter_recovery(&mut self, cx: &mut Context<Self>) {
        let b = &mut self.recovery;
        let Some(catalog) = b.catalog.clone() else {
            return;
        };
        let current = b.current_path.clone();
        let query = self.fields[14]
            .read(cx)
            .value()
            .trim()
            .replace('\\', "/")
            .to_lowercase();
        b.path_page = 0;
        b.filtering = None;
        b.hits = None;
        b.generation = Arc::new(());
        cx.notify();
        if current.is_none() && query.is_empty() {
            return;
        }
        let owner = Arc::new(());
        let token = Arc::downgrade(&owner);
        b.filtering = Some(owner);
        let cancel = token.clone();
        let job = cx.background_executor().spawn(async move {
            let mut hits = vec![];
            for (i, path) in catalog.paths().iter().enumerate() {
                if i % 128 == 0 && cancel.strong_count() == 0 {
                    return None;
                }
                if current.as_deref().map_or_else(
                    || catalog.matches_path(path, &query),
                    |target| catalog.matches_current_path(path, target),
                ) {
                    hits.push(i);
                }
            }
            Some(hits)
        });
        cx.spawn(async move |this, cx| {
            let Some(hits) = job.await else { return };
            let _ = this.update(cx, |s, cx| {
                let b = &mut s.recovery;
                if b.filtering
                    .as_ref()
                    .is_some_and(|id| token.ptr_eq(&Arc::downgrade(id)))
                {
                    b.hits = Some(hits);
                    b.filtering = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn browse_recovery(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        let b = &mut self.recovery;
        if b.restoring || !Arc::ptr_eq(&self.vault_session, &desk.read(cx).vault_session) {
            return;
        }
        if b.composing(cx) {
            return;
        }
        let confirmation = b.confirm_expiry.take();
        if let Action::AskExpiry(period) = &action {
            b.confirm_expiry = Some(*period);
            b.generation = Arc::new(());
            cx.notify();
            return;
        }
        if let Action::SetExpiry(period) = &action {
            if period.is_some() && confirmation != *period {
                return;
            }
            b.generation = Arc::new(());
            self.apply(Setting::AutoRetention(*period), cx);
            return;
        }
        b.generation = Arc::new(());
        let catalog = if matches!(&action, Action::Versions(_)) {
            b.catalog.clone()
        } else {
            None
        };
        b.request = None;
        b.message.clear();
        cx.notify();
        let action = match action {
            Action::ClearPath => {
                b.current_path = None;
                self.filter_recovery(cx);
                return;
            }
            Action::Exact => {
                let raw = self.fields[14].read(cx).value();
                let mut path = raw.trim().replace('\\', "/");
                if path.is_empty() {
                    b.message = self
                        .language
                        .text(
                            "Укажите путь к заметке, холсту, базе или вложению",
                            "Enter a note, Canvas, Bases or attachment path",
                        )
                        .into();
                    return;
                }
                if !path.to_ascii_lowercase().ends_with(".md")
                    && !path.to_ascii_lowercase().ends_with(".canvas")
                    && !path.to_ascii_lowercase().ends_with(".base")
                    && !vault::pair::attachment_path(&path)
                {
                    path.push_str(".md")
                }
                Action::Versions(path)
            }
            Action::Fields(_) | Action::ReviewFields => {
                let Some(fields) = b.preview.as_ref().and_then(|(_, p)| p.structured_fields())
                else {
                    return;
                };
                let last = fields.len().div_ceil(CHUNK).saturating_sub(1);
                match action {
                    Action::Fields(true) => b.field_page = (b.field_page + 1).min(last),
                    Action::Fields(false) => b.field_page = b.field_page.saturating_sub(1),
                    _ => b.reviewed = b.field_page == last,
                }
                return;
            }
            Action::Page(n) => {
                if b.changes.is_some() {
                    b.changes_page = n
                } else if b.preview.is_some() {
                    b.text_page = n
                } else if b.selected.is_some() {
                    b.version_page = n
                } else {
                    b.path_page = n
                }
                return;
            }
            Action::ChoosePath => return,
            Action::Automatic => {
                b.destination = None;
                return;
            }
            Action::FullText => {
                b.changes = None;
                return;
            }
            Action::Back => {
                b.changes = None;
                b.destination = None;
                if b.preview.take().is_none() {
                    b.selected = None;
                    b.versions.clear();
                }
                b.saved = None;
                return;
            }
            Action::Cancel => return,
            Action::Copy => {
                if let Some((_, preview)) = &b.preview {
                    cx.write_to_clipboard(ClipboardItem::new_string(preview.text.clone()));
                    b.message = self.language.text("Текст скопирован", "Text copied").into();
                }
                return;
            }
            Action::Restore | Action::RestoreAttachment | Action::RestoreAs(_) => {
                let Some((_, preview)) = &b.preview else {
                    return;
                };
                if b.saved.is_some() {
                    return;
                }
                let target = match action {
                    Action::RestoreAs(path)
                        if b.destination.as_ref().is_some_and(|field| {
                            field.read(cx).value().as_ref() == path.as_str()
                        }) =>
                    {
                        if let Err(message) = desk.read(cx).v.validate_preview_copy(preview, &path)
                        {
                            b.message = message;
                            return;
                        }
                        ArchiveTarget::Exact(path)
                    }
                    Action::RestoreAttachment
                        if b.destination.is_none() && preview.can_restore_attachment() =>
                    {
                        ArchiveTarget::OriginalAttachment
                    }
                    Action::Restore if b.destination.is_none() => ArchiveTarget::Numbered,
                    _ => return,
                };
                let target = if preview.structured_fields().is_some() {
                    if !b.reviewed {
                        return;
                    }
                    match target {
                        ArchiveTarget::Exact(path) => ArchiveTarget::ReviewedDocument(Some(path)),
                        ArchiveTarget::Numbered => ArchiveTarget::ReviewedDocument(None),
                        _ => return,
                    }
                } else {
                    target
                };
                let preview = preview.clone();
                let job = desk.update(cx, |d, cx| {
                    d.start_recovery(move |v| target.restore(v, &preview), cx)
                });
                let job = match job {
                    Ok(job) => job,
                    Err(message) => {
                        b.message = message;
                        return;
                    }
                };
                let request = Arc::new(());
                b.restoring = true;
                b.request = Some(request.clone());
                cx.spawn(async move |this, cx| {
                    let Some(result) = job.await else { return };
                    let _ = this.update(cx, |s, cx| {
                        let b = &mut s.recovery;
                        if !b.request.as_ref().is_some_and(|r| Arc::ptr_eq(r, &request)) {
                            return;
                        }
                        b.restoring = false;
                        b.request = None;
                        b.generation = Arc::new(());
                        match result {
                            Ok((path, _)) => b.saved = Some(path),
                            Err(e) => b.message = e,
                        }
                        cx.notify()
                    });
                })
                .detach();
                return;
            }
            other => other,
        };
        let comparison = if matches!(action, Action::Changes) {
            let Some((index, preview)) = &b.preview else {
                return;
            };
            let Some(previous) = vault::RecoveryVersion::previous_snapshot(&b.versions, *index)
            else {
                return;
            };
            Some((previous, b.versions[previous].clone(), preview.clone()))
        } else {
            None
        };
        let disk = if matches!(action, Action::DiskChanges) {
            b.preview.as_ref().map(|(_, p)| p.clone())
        } else {
            None
        };
        let request = Arc::new(());
        b.request = Some(request.clone());
        let cancel = Arc::downgrade(&request);
        let vault = desk.read(cx).v.clone();
        let version = if let Action::Preview(i) = &action {
            b.versions.get(*i).cloned()
        } else {
            None
        };
        let job = cx.background_executor().spawn(async move {
            let cancelled = || cancel.strong_count() == 0;
            match action {
                Action::Search => vault
                    .recovery_catalog(cancelled)
                    .map(|paths| Response::Paths(paths, None)),
                Action::Previous(path) => vault
                    .recovery_catalog(cancelled)
                    .map(|paths| Response::Paths(paths, Some(path))),
                Action::Versions(path) => vault
                    .recovery_listing(&path, catalog.as_deref(), cancelled)
                    .map(|rows| Response::Versions(path, rows)),
                Action::Changes => {
                    let (i, previous, preview) = comparison.ok_or("Нет снимка для сравнения")?;
                    vault
                        .recovery_changes(&preview, &previous)
                        .map(|changes| Response::Changes(Some(i), changes))
                }
                Action::DiskChanges => vault
                    .recovery_disk_changes(disk.as_deref().ok_or("Нет версии для сравнения")?)
                    .map(|(changes, _)| Response::Changes(None, changes)),
                Action::Preview(i) => vault
                    .preview_recovery(&version.ok_or("Версия недоступна".to_owned())?)
                    .map(|p| Response::Preview(i, p)),
                _ => unreachable!(),
            }
        });
        let token = Arc::downgrade(&request);
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                let b = &mut s.recovery;
                if !b
                    .request
                    .as_ref()
                    .is_some_and(|r| token.ptr_eq(&Arc::downgrade(r)))
                {
                    return;
                }
                b.request = None;
                b.generation = Arc::new(());
                match result {
                    Ok(Response::Paths(catalog, current)) => {
                        b.current_path = current;
                        b.selected = None;
                        b.versions.clear();
                        b.version_page = 0;
                        b.skipped = 0;
                        b.catalog = Some(Arc::new(catalog));
                        s.filter_recovery(cx);
                    }
                    Ok(Response::Versions(path, versions)) => {
                        b.selected = Some(path);
                        b.skipped = versions.skipped;
                        b.versions = versions.entries;
                        b.version_page = 0;
                    }
                    Ok(Response::Changes(i, changes)) => {
                        b.changes = Some((i, changes));
                        b.changes_page = 0;
                    }
                    Ok(Response::Preview(i, p)) => {
                        b.changes = None;
                        b.destination = None;
                        b.field_page = 0;
                        b.reviewed = false;
                        b.preview = Some((i, Arc::new(p)));
                        b.version_page = i / LIMIT;
                        b.text_page = 0;
                        b.saved = None;
                    }
                    Err(msg) => b.message = msg,
                }
                cx.notify()
            });
        })
        .detach();
    }

    fn recovery_button(
        &self,
        id: usize,
        label: impl Into<String>,
        action: Action,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let generation = self.recovery.generation.clone();
        let text = label.into();
        div()
            .id(("recovery", id))
            .tab_index(0)
            .role(Role::Button)
            .aria_label(text.clone())
            .rounded_md()
            .cursor_pointer()
            .px_2()
            .py_1()
            .bg(rgba(0x88888818))
            .hover(|d| d.bg(rgba(0x88888838)))
            .child(text)
            .on_click(cx.listener(move |s, _, w, cx| {
                if !Arc::ptr_eq(&generation, &s.recovery.generation) {
                    return;
                }
                if matches!(action, Action::ChoosePath) {
                    let b = &mut s.recovery;
                    if b.preview.is_none()
                        || b.saved.is_some()
                        || b.restoring
                        || b.destination.is_some()
                    {
                        return;
                    }
                    let field = cx.new(|cx| {
                        InputState::new(w, cx)
                            .placeholder(s.language.text("Папка/Имя.ext", "Folder/Name.ext"))
                            .validate(|value, _| {
                                value.len() <= 4096 && !value.chars().any(char::is_control)
                            })
                    });
                    cx.subscribe(
                        &field,
                        |s, field, event: &gpui_component::input::InputEvent, cx| {
                            if matches!(event, gpui_component::input::InputEvent::Change)
                                && s.recovery.destination.as_ref() == Some(&field)
                            {
                                s.recovery.generation = Arc::new(());
                                s.recovery.message.clear();
                                cx.notify();
                            }
                        },
                    )
                    .detach();
                    b.generation = Arc::new(());
                    b.message.clear();
                    field.update(cx, |input, cx| input.focus(w, cx));
                    b.destination = Some(field);
                    cx.notify();
                } else {
                    s.browse_recovery(action.clone(), cx);
                }
            }))
    }
    fn recovery_pager(&self, page: usize, count: usize, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .gap_2()
            .items_center()
            .when(page > 0, |d| {
                d.child(self.recovery_button(1, "←", Action::Page(page - 1), cx))
            })
            .child(format!("{} / {}", page + 1, count.max(1)))
            .when(page + 1 < count, |d| {
                d.child(self.recovery_button(2, "→", Action::Page(page + 1), cx))
            })
    }
    pub(super) fn recovery_view(&self, desk: &Desk, muted: Rgba, cx: &Context<Self>) -> Div {
        let l = self.language;
        let b = &self.recovery;
        let mut area=div().flex().flex_col().gap_2().py_3().min_w_0()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(l.text("Просмотр сохранённых версий", "Saved versions")))
            .child(div().text_xs().text_color(muted).child(if desk.workspace.recovery_enabled{
                l.text("Доступны снимки заметок, холстов и баз, черновики, корзина и архив удалённых и заменённых при синхронизации вложений.", "Browse note, Canvas and Bases snapshots, drafts, trash and attachments removed from the explorer or replaced during sync.")
            }else{l.text("Новые снимки заметок отключены. Архив вложений, старые версии, черновики и корзина доступны.", "Snapshots are off. Previous versions, drafts, trash and archived attachments remain available.")}));
        if !b.message.is_empty() {
            area = area.child(div().text_color(desk.accent()).child(b.message.clone()))
        }
        if b.restoring {
            return area.child(l.text(
                "Проверяем и сохраняем файл…",
                "Verifying and saving the file…",
            ));
        }
        if b.request.is_some() {
            return area
                .child(l.text("Загрузка…", "Loading…"))
                .child(self.recovery_button(3, l.text("Отменить", "Cancel"), Action::Cancel, cx));
        }
        if b.selected.is_none() {
            let period = desk.workspace.retention;
            let enabled = desk.workspace.automatic_expiry().is_some();
            area = area.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(l.text("Автоочистка истории", "Automatic history cleanup")),
            );
            if enabled {
                area = area.child(self.recovery_button(
                    20,
                    format!(
                        "{} · {}",
                        l.text("Отключить автоочистку", "Disable automatic cleanup"),
                        period.label_in(l)
                    ),
                    Action::SetExpiry(None),
                    cx,
                ));
            } else if period == vault::Retention::Unlimited || !desk.workspace.recovery_enabled {
                area = area.child(l.text(
                    "Для автоочистки включите восстановление и выберите срок хранения.",
                    "Enable file recovery and set a retention period to use automatic cleanup.",
                ));
            } else if b.confirm_expiry == Some(period) {
                area = area.child(format!("{} · {}. {}", l.text("Срок хранения", "Retention"),period.label_in(l),
                    l.text("Приложение будет безвозвратно удалять старые снимки закрытых заметок в этом хранилище. Последний проверенный снимок и черновики останутся.", "Older snapshots of closed notes in this vault will be permanently deleted. The latest verified snapshot and drafts are kept.")))
                    .child(self.recovery_button(21,l.text("Подтвердить автоматическое удаление", "Confirm automatic deletion"),Action::SetExpiry(Some(period)),cx))
                    .child(self.recovery_button(22,l.text("Отмена", "Cancel"),Action::Cancel,cx));
            } else {
                area = area.child(self.recovery_button(
                    20,
                    l.text("Настроить автоочистку…", "Set up automatic cleanup…"),
                    Action::AskExpiry(period),
                    cx,
                ));
            }
            if let Some(result) = &desk.history_expiry.report {
                area = area.child(match result {
                    Ok(r) => format!(
                        "{} · {} ({} {}) · {} {}",
                        l.text("Удалено снимков", "Snapshots removed"),
                        r.removed,
                        r.bytes,
                        l.text("байт", "bytes"),
                        l.text("Пропущено с ошибкой", "Skipped with errors"),
                        r.skipped
                    ),
                    Err(_) => l
                        .text(
                            "Очистка прервана. Проверьте настройки и историю.",
                            "Cleanup interrupted. Check settings and history.",
                        )
                        .to_owned(),
                });
            }
        }
        let skipped = if b.selected.is_some() {
            b.skipped
        } else {
            b.catalog.as_ref().map_or(0, |c| c.skipped())
        };
        if skipped > 0 {
            area = area.child(div().text_sm().child(format!(
                "{} · {skipped}. {}",
                l.text("Пропущено записей", "Skipped entries"),
                l.text(
                    "Не удалось прочитать или проверить данные. Список может быть неполным.",
                    "Some entries could not be verified. The list may be incomplete."
                )
            )));
        }
        if let Some(path) = &b.selected {
            area = area
                .child(self.recovery_button(
                    4,
                    if b.preview.is_some() {
                        l.text("← К версиям", "← Versions")
                    } else if b.current_path.is_some() {
                        l.text("← К именам", "← Paths")
                    } else {
                        l.text("← К поиску", "← Search")
                    },
                    Action::Back,
                    cx,
                ))
                .child(path.clone());
            if b.preview.is_none() && b.current_path.is_none() {
                area = area.child(self.recovery_button(
                    7,
                    l.text("Найти по прежним именам", "Search previous names"),
                    Action::Previous(path.clone()),
                    cx,
                ));
            }
            if let Some(current) = b.catalog.as_ref().and_then(|c| c.renamed_to(path)) {
                area = area.child(div().text_xs().text_color(muted).child(format!(
                    "{} · {current}. {}",
                    l.text("Новое имя по журналу", "Recorded new path"),
                    l.text(
                        "Показаны версии по прежнему пути.",
                        "Showing versions at the original path."
                    )
                )));
            }
            if let Some((i, p)) = &b.preview {
                if b.destination.is_none() {
                    let mut nav = div().flex().flex_wrap().gap_2().items_center();
                    if *i > 0 {
                        nav = nav.child(self.recovery_button(
                            13,
                            l.text("← Новее", "← Newer"),
                            Action::Preview(*i - 1),
                            cx,
                        ));
                    }
                    nav = nav.child(format!("{} / {}", *i + 1, b.versions.len()));
                    if *i + 1 < b.versions.len() {
                        nav = nav.child(self.recovery_button(
                            14,
                            l.text("Старее →", "Older →"),
                            Action::Preview(*i + 1),
                            cx,
                        ));
                    }
                    area = area.child(nav);
                }
                if let Some((previous, changes)) = &b.changes {
                    let pages = changes.text.len().div_ceil(CHUNK).max(1);
                    let page = b.changes_page.min(pages - 1);
                    let start = changes.text.floor_char_boundary(page * CHUNK);
                    let end = changes.text.floor_char_boundary((page + 1) * CHUNK);
                    let title = match previous {
                        Some(previous) => format!(
                            "{} → {}",
                            b.versions[*previous].label_in(l),
                            b.versions[*i].label_in(l)
                        ),
                        None => format!(
                            "{} → {}",
                            b.versions[*i].label_in(l),
                            l.text(
                                "Файл на диске в момент сравнения",
                                "File on disk at comparison time"
                            )
                        ),
                    };
                    return area
                        .child(title)
                        .child(self.recovery_button(
                            12,
                            l.text("Показать весь текст", "Show full text"),
                            Action::FullText,
                            cx,
                        ))
                        .children(previous.map(|index| {
                            self.recovery_button(
                                15,
                                l.text("Открыть исходный снимок", "Open earlier snapshot"),
                                Action::Preview(index),
                                cx,
                            )
                        }))
                        .child(format!("+{}  −{}", changes.added, changes.removed))
                        .child(self.recovery_pager(page, pages, cx))
                        .child(
                            div()
                                .id(("recovery-changes", page))
                                .bg(desk.panel())
                                .rounded_md()
                                .p_3()
                                .max_h(px(320.))
                                .overflow_scroll()
                                .map(crate::fonts::code_style)
                                .child(if changes.text.is_empty() {
                                    l.text("Нет изменений", "No changes").to_owned()
                                } else {
                                    changes.text[start..end].to_owned()
                                }),
                        );
                }
                if b.destination.is_none()
                    && vault::RecoveryVersion::previous_snapshot(&b.versions, *i).is_some()
                {
                    area = area.child(self.recovery_button(
                        12,
                        l.text("Показать изменения", "Show changes"),
                        Action::Changes,
                        cx,
                    ));
                }
                if b.destination.is_none() && desk.v.can_compare_recovery_disk(p) {
                    area = area.child(self.recovery_button(
                        28,
                        l.text("Сравнить с файлом на диске", "Compare with file on disk"),
                        Action::DiskChanges,
                        cx,
                    ));
                }
                let pages = p.text.len().div_ceil(CHUNK).max(1);
                let page = b.text_page.min(pages - 1);
                let start = p.text.floor_char_boundary(page * CHUNK);
                let end = p.text.floor_char_boundary((page + 1) * CHUNK);
                area = area
                    .child(b.versions[*i].label_in(l))
                    .child(self.recovery_pager(page, pages, cx))
                    .child(
                        div()
                            .id(("recovery-preview", page))
                            .bg(desk.panel())
                            .rounded_md()
                            .p_3()
                            .max_h(px(260.))
                            .overflow_scroll()
                            .map(crate::fonts::code_style)
                            .child(if p.text.is_empty() {
                                l.text("Пустой файл", "Empty file").to_owned()
                            } else {
                                p.text[start..end].to_owned()
                            }),
                    )
                    .child(self.recovery_button(
                        5,
                        if p.attachment() {
                            l.text("Скопировать сведения", "Copy details")
                        } else {
                            l.text("Скопировать весь текст", "Copy full text")
                        },
                        Action::Copy,
                        cx,
                    ));
                if let Some(fields) = p.structured_fields()
                    && !b.reviewed
                {
                    let page = b.field_page;
                    let count = fields.len().div_ceil(CHUNK).max(1);
                    let from = fields.floor_char_boundary(page * CHUNK);
                    let to = fields.floor_char_boundary((page + 1) * CHUNK);
                    area = area
                        .child(format!(
                            "{} · {} / {}",
                            if p.is_base_snapshot() {
                                l.text("Дополнительные поля Bases", "Bases extra fields")
                            } else {
                                l.text("Дополнительные поля Canvas", "Canvas extra fields")
                            },
                            page + 1,
                            count
                        ))
                        .child(
                            div()
                                .id(("archive-canvas-fields", page))
                                .max_h(px(240.))
                                .overflow_scroll()
                                .map(crate::fonts::code_style)
                                .child(if fields.is_empty() {
                                    l.text("Дополнительных полей нет", "No extra fields")
                                        .to_owned()
                                } else {
                                    fields[from..to].to_owned()
                                }),
                        );
                    if page > 0 {
                        area = area.child(self.recovery_button(
                            30,
                            l.text("← Назад", "← Back"),
                            Action::Fields(false),
                            cx,
                        ));
                    }
                    return if page + 1 < count {
                        area.child(self.recovery_button(
                            31,
                            l.text("Следующие поля →", "Next fields →"),
                            Action::Fields(true),
                            cx,
                        ))
                    } else {
                        area.child(self.recovery_button(
                            32,
                            l.text("Подтверждаю проверку полей", "Confirm field review"),
                            Action::ReviewFields,
                            cx,
                        ))
                    };
                }
                if let Some(saved) = &b.saved {
                    return area.child(format!(
                        "{} · {saved}",
                        l.text("Файл сохранён", "File saved")
                    ));
                }
                if let Some(field) = &b.destination {
                    let path = field.read(cx).value().to_string();
                    area = area
                        .child(l.text(
                            "Укажите существующую папку и свободное имя с тем же расширением. Архив сохранится.",
                            "Use an existing folder and an unused name with the original extension. The archive is kept.",
                        ))
                        .child(Input::new(field))
                        .child(div().text_xs().text_color(muted).child(crate::hotkeys::display_chord(l.text(
                            "Ctrl+Enter — сохранить копию · Esc — отменить выбор пути",
                            "Ctrl+Enter to save a copy · Esc to cancel path selection",
                        ))))
                        .child(self.recovery_button(12, l.text("← К вариантам восстановления", "← Restore options"), Action::Automatic, cx));
                    if path.is_empty() || field.read(cx).is_composing() {
                        return area;
                    }
                    if let Err(message) = desk.v.validate_preview_copy(p, &path) {
                        return area.child(div().text_sm().child(message));
                    }
                    return area.child(self.recovery_button(
                        11,
                        format!("{} · {path}", l.text("Сохранить копию", "Save copy")),
                        Action::RestoreAs(path),
                        cx,
                    ));
                }
                area = area.child(self.recovery_button(
                    10,
                    l.text("Сохранить копию как…", "Save copy as…"),
                    Action::ChoosePath,
                    cx,
                ));
                if p.can_restore_attachment() {
                    area = area.child(self.recovery_button(
                        9,
                        l.text(
                            "Вернуть вложение по исходному пути",
                            "Restore attachment to original path",
                        ),
                        Action::RestoreAttachment,
                        cx,
                    ));
                }
                return area
                    .child(format!(
                        "{} · {}",
                        l.text("Папка для новой копии", "Destination folder"),
                        p.folder_path()
                            .unwrap_or(l.text("Корень хранилища", "Vault root"))
                    ))
                    .child(self.recovery_button(
                        6,
                        l.text(
                            "Восстановить в отдельную копию",
                            "Restore as a separate copy",
                        ),
                        Action::Restore,
                        cx,
                    ));
            }
            if b.versions.is_empty() {
                return area.child(l.text(
                    "Для этого пути не найдено доступных версий.",
                    "No versions available for this path.",
                ));
            }
            area = area.child(self.recovery_pager(
                b.version_page,
                b.versions.len().div_ceil(LIMIT),
                cx,
            ));
            for (i, item) in b
                .versions
                .iter()
                .enumerate()
                .skip(b.version_page * LIMIT)
                .take(LIMIT)
            {
                area = area.child(self.recovery_button(
                    10 + i,
                    item.label_in(l),
                    Action::Preview(i),
                    cx,
                ))
            }
            return area;
        }
        if let Some(target) = &b.current_path {
            area = area
                .child(self.recovery_button(
                    4,
                    l.text("← К поиску", "← Search"),
                    Action::ClearPath,
                    cx,
                ))
                .child(l.text(
                    "Точный путь и прежние имена по журналу",
                    "Exact path and recorded previous names",
                ))
                .child(target.clone())
                .child(self.recovery_button(
                    7,
                    l.text("Обновить список", "Refresh list"),
                    Action::Previous(target.clone()),
                    cx,
                ));
        } else {
            area=area.child(div().text_xs().text_color(muted).child(l.text("Ищите по прежнему или новому имени. Стрелка показывает переименование по журналу. Для точного поиска укажите путь версии от корня хранилища.", "Search by old or new name. Arrows show recorded renames. For an exact match, enter the original vault-relative path.")))
            .child(Input::new(&self.fields[14]))
            .child(div().flex().flex_wrap().gap_2()
                .child(self.recovery_button(7,if b.catalog.is_some(){l.text("Обновить список", "Refresh list")}else{l.text("Показать файлы", "List files")},Action::Search,cx))
                .child(self.recovery_button(8,l.text("Открыть по пути", "Open exact path"),Action::Exact,cx)));
        }
        let Some(catalog) = &b.catalog else {
            return area;
        };
        if b.filtering.is_some() {
            return area.child(l.text("Поиск по пути…", "Searching paths…"));
        }
        let paths = catalog.paths();
        let count = b.hits.as_ref().map_or(paths.len(), Vec::len);
        if count == 0 {
            return area.child(if paths.is_empty() && catalog.skipped() > 0 {
                l.text(
                    "Нет доступных путей. Проверьте архив и обновите список.",
                    "No paths available. Check the archive and refresh the list.",
                )
            } else {
                l.text("Нет совпадений", "No matches")
            });
        }
        let pages = count.div_ceil(LIMIT);
        let page = b.path_page.min(pages - 1);
        area = area.child(self.recovery_pager(page, pages, cx));
        for (i, row) in (page * LIMIT..count).take(LIMIT).enumerate() {
            let path = &paths[b.hits.as_ref().map_or(row, |hits| hits[row])];
            area = area.child(
                self.recovery_button(
                    10 + i,
                    catalog
                        .renamed_to(path)
                        .map_or_else(|| path.clone(), |current| format!("{path} → {current}")),
                    Action::Versions(path.clone()),
                    cx,
                ),
            )
        }
        area
    }
}
