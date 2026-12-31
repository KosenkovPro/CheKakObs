use super::*;
use crate::recovery_panel::ArchiveTarget;

// Do not discard an active preview, import or shortcut capture in another window.
pub(super) fn show_archive(
    handle: AnyWindowHandle,
    session: &Arc<()>,
    path: String,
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
                panel.fields[14].update(cx, |input, cx| {
                    input.set_value(path, w, cx);
                    input.focus(w, cx);
                });
                // The caller still holds Desk mutably during the window update.
                let target = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = target.update(cx, |s, cx| {
                        if s.page == 13 && Arc::ptr_eq(&stamp, &s.recovery.generation) {
                            s.browse_recovery(Action::Search, cx);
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
    hits: Option<Vec<usize>>,
    filtering: Option<Arc<()>>,
    skipped: usize,
    generation: Arc<()>,
    selected: Option<String>,
    versions: Vec<vault::RecoveryVersion>,
    preview: Option<(usize, Arc<vault::RecoveryPreview>)>,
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
    Search,
    Exact,
    Versions(String),
    Preview(usize),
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
    Paths(vault::RecoveryCatalog),
    Versions(String, vault::RecoveryListing<vault::RecoveryVersion>),
    Preview(usize, vault::RecoveryPreview),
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
            "enter" if m.control && !m.alt && !m.shift && !m.platform && !m.function => {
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
        if query.is_empty() {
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
                if catalog.matches_path(path, &query) {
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
            Action::Exact => {
                let raw = self.fields[14].read(cx).value();
                let mut path = raw.trim().replace('\\', "/");
                if path.is_empty() {
                    b.message = self
                        .language
                        .text(
                            "Укажите путь к заметке или вложению",
                            "Enter a note or attachment path",
                        )
                        .into();
                    return;
                }
                if !path.to_ascii_lowercase().ends_with(".md")
                    && !vault::pair::attachment_path(&path)
                {
                    path.push_str(".md")
                }
                Action::Versions(path)
            }
            Action::Page(n) => {
                if b.preview.is_some() {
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
            Action::Back => {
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
                Action::Search => vault.recovery_catalog(cancelled).map(Response::Paths),
                Action::Versions(path) => vault
                    .recovery_listing(&path, catalog.as_deref(), cancelled)
                    .map(|rows| Response::Versions(path, rows)),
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
                    Ok(Response::Paths(catalog)) => {
                        b.catalog = Some(Arc::new(catalog));
                        s.filter_recovery(cx);
                    }
                    Ok(Response::Versions(path, versions)) => {
                        b.selected = Some(path);
                        b.skipped = versions.skipped;
                        b.versions = versions.entries;
                        b.version_page = 0;
                    }
                    Ok(Response::Preview(i, p)) => {
                        b.destination = None;
                        b.preview = Some((i, Arc::new(p)));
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
                l.text("Доступны снимки заметок, черновики, корзина и архив удалённых и заменённых при синхронизации вложений.", "Browse snapshots, drafts, trash and attachments removed from the explorer or replaced during sync.")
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
                    } else {
                        l.text("← К поиску", "← Search")
                    },
                    Action::Back,
                    cx,
                ))
                .child(path.clone());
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
                            .font_family(crate::fonts::mono())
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
                        .child(div().text_xs().text_color(muted).child(l.text(
                            "Ctrl+Enter — сохранить копию · Esc — отменить выбор пути",
                            "Ctrl+Enter to save a copy · Esc to cancel path selection",
                        )))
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
        area=area.child(div().text_xs().text_color(muted).child(l.text("Ищите по прежнему или новому имени. Стрелка показывает переименование по журналу. Для точного поиска укажите путь версии от корня хранилища.", "Search by old or new name. Arrows show recorded renames. For an exact match, enter the original vault-relative path.")))
            .child(Input::new(&self.fields[14]))
            .child(div().flex().flex_wrap().gap_2()
                .child(self.recovery_button(7,if b.catalog.is_some(){l.text("Обновить список", "Refresh list")}else{l.text("Показать файлы", "List files")},Action::Search,cx))
                .child(self.recovery_button(8,l.text("Открыть по пути", "Open exact path"),Action::Exact,cx)));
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
