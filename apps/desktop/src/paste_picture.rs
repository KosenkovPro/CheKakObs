use super::*;
use std::sync::Weak;

pub(super) enum Source {
    Clipboard(Vec<u8>),
    ClipboardFiles(Vec<std::path::PathBuf>),
    Picker,
    Files(vault::AttachmentSources),
}

enum Prepared {
    Picture(vault::PreparedPicture),
    Files(vault::PreparedAttachments),
}

#[derive(Default)]
pub(super) struct PasteState {
    pub(super) sequence: u64,
    task: Weak<()>,
    result: Option<vault::Result<Vec<String>>>,
    warning: Option<String>,
}

impl PasteState {
    pub(super) fn pending(&self) -> bool {
        self.task.strong_count() > 0
    }

    pub(super) fn snapshot(&self) -> serde_json::Value {
        let (state, path, error) = match &self.result {
            Some(Ok(paths)) => ("inserted", paths.first(), None),
            Some(Err(message)) => ("failed", None, Some(message)),
            None if self.pending() => ("pending", None, None),
            None if self.sequence != 0 => ("cancelled", None, None),
            None => ("idle", None, None),
        };
        let paths = self.result.as_ref().and_then(|r| r.as_ref().ok());
        serde_json::json!({"sequence":self.sequence,"state":state,"path":path,"paths":paths,"error":error,"warning":self.warning})
    }
}

impl Desk {
    pub(super) fn paste_picture(
        &mut self,
        id: EntityId,
        item: Option<ClipboardItem>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let result = item
            .ok_or_else(|| "Буфер обмена пуст".to_string())
            .and_then(|item| self.start_picture_paste(id, item, w, cx));
        if let Err(message) = &result
            && let Some(tab) = self.tabs.iter_mut().find(|t| t.e.entity_id() == id)
            && !tab.picture_paste.pending()
        {
            tab.picture_paste.sequence = tab.picture_paste.sequence.wrapping_add(1);
            tab.picture_paste.result = Some(Err(message.clone()));
            tab.picture_paste.warning = None;
            cx.notify();
        }
        result
    }

    fn start_picture_paste(
        &mut self,
        id: EntityId,
        item: ClipboardItem,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !matches!(item.entries(), [ClipboardEntry::Image(_)]) {
            return Err("Скопируйте одно изображение в буфер обмена".into());
        }
        let Some(ClipboardEntry::Image(image)) = item.into_entries().next() else {
            return Err("Не удалось получить изображение".into());
        };
        self.start_attachment(id, Source::Clipboard(image.bytes), None, w, cx)
    }

    pub(super) fn start_attachment(
        &mut self,
        id: EntityId,
        source: Source,
        drop_at: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        let window = w.window_handle();
        let detached = self
            .window_tab(window)
            .is_some_and(|t| t.e.entity_id() == id);
        if (!detached
            && (self.preview()
                || self.special_view()
                || self.graph.is_some()
                || self
                    .tabs
                    .get(self.active)
                    .is_none_or(|t| t.popout.is_some() || t.e.entity_id() != id)))
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return Err("Откройте редактор заметки".into());
        }
        let t = self
            .tabs
            .iter_mut()
            .find(|t| t.e.entity_id() == id)
            .ok_or("Заметка закрыта")?;
        if t.picture_paste.pending() || t.html_paste.pending() {
            return Err(lang
                .text(
                    "Дождитесь завершения вставки",
                    "Wait for the current paste to finish",
                )
                .into());
        }
        let editor = t.e.clone();
        let e = editor.read(cx);
        let selections = e.selections();
        let range = match (drop_at, selections.as_slice()) {
            (Some(at), _) => at..at,
            (None, [(r, _)]) => r.clone(),
            _ => {
                return Err(lang
                    .text("Оставьте одно место вставки", "Choose one insertion point")
                    .into());
            }
        };
        if t.opening || t.conflict.is_some() || !e.can_replace_exact_range(&range) {
            return Err(lang
                .text(
                    "Вставка вложений сейчас недоступна",
                    "Cannot attach files here",
                )
                .into());
        }
        let review = if let Source::ClipboardFiles(paths) = &source {
            if !(1..=32).contains(&paths.len()) {
                return Err(lang
                    .text("Выберите от 1 до 32 вложений", "Choose 1 to 32 attachments")
                    .into());
            }
            let mut list = String::new();
            for path in paths {
                let name =
                    path.to_str()
                        .filter(|name| {
                            path.is_absolute() && !name.chars().any(|c| {
                                c.is_control()
                                    || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
                            })
                        })
                        .ok_or_else(|| {
                            lang.text("Недопустимый путь вложения", "Invalid attachment path")
                                .to_owned()
                        })?;
                list.push('\n');
                list.push_str(name);
            }
            Some(
                rfd::AsyncMessageDialog::new()
                    .set_parent(&*w)
                    .set_title(lang.text("Вставка вложений", "Paste attachments"))
                    .set_description(format!(
                        "{}\n{}\n{}",
                        lang.text(
                            "Скопировать файлы из буфера в хранилище для заметки?",
                            "Copy clipboard files to the vault for this note?"
                        ),
                        t.n.path,
                        list
                    ))
                    .set_buttons(rfd::MessageButtons::OkCancel),
            )
        } else {
            None
        };
        let epoch = e.selection_epoch();
        let text = e.value();
        let path = t.n.path.clone();
        let mut rev = t.n.rev.clone();
        let session = Arc::downgrade(&self.vault_session);
        let format = self.workspace.links;
        let folder = self.workspace.attachment_folder.clone();
        let v = self.v.clone();
        let ticket = Arc::new(());
        t.picture_paste = PasteState {
            sequence: t.picture_paste.sequence.wrapping_add(1),
            task: Arc::downgrade(&ticket),
            result: None,
            warning: None,
        };
        editor.update(cx, |e, cx| e.focus(w, cx));
        let picker = if matches!(source, Source::Picker) {
            Some(
                rfd::AsyncFileDialog::new()
                    .set_parent(&*w)
                    .set_title(lang.text("Выберите вложения", "Choose attachments"))
                    .add_filter(
                        lang.text(
                            "Изображения, PDF, аудио и видео",
                            "Images, PDFs, audio and video",
                        ),
                        &[
                            "png", "jpg", "jpeg", "bmp", "webp", "gif", "svg", "pdf", "mp3", "ogg",
                            "opus", "wav", "m4a", "flac", "mp4", "webm", "3gp", "ogv", "mov",
                            "mkv",
                        ],
                    )
                    .pick_files(),
            )
        } else {
            None
        };
        self.status = lang
            .text("Подготовка вложений…", "Preparing attachments…")
            .into();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let source = if let Some(dialog) = picker {
                dialog.await.map(|files| {
                    Source::Files(vault::AttachmentSources::Local(
                        files
                            .into_iter()
                            .map(|file| file.path().to_owned())
                            .collect(),
                    ))
                })
            } else if let Source::ClipboardFiles(paths) = source {
                if let Some(dialog) = review
                    && dialog.show().await == rfd::MessageDialogResult::Ok
                {
                    Some(Source::Files(vault::AttachmentSources::Local(paths)))
                } else {
                    None
                }
            } else {
                Some(source)
            };
            // The picker can outlive a vault or a tab. Do not start a copy
            // against a detached workspace. Accept our own exact autosave.
            let mut source = source;
            if matches!(source, Some(Source::Files(_))) {
                let current = this
                    .update(cx, |s, cx| {
                        let Some(tab) = s.tabs.iter().find(|t| t.e == editor) else {
                            return false;
                        };
                        let field = editor.read(cx);
                        if !session.ptr_eq(&Arc::downgrade(&s.vault_session))
                            || !tab.picture_paste.task.ptr_eq(&Arc::downgrade(&ticket))
                            || tab.n.path != path
                            || tab.conflict.is_some()
                            || tab.opening
                            || s.move_progress.is_some()
                            || s.review.is_some()
                            || field.selection_epoch() != epoch
                            || field.value() != text
                            || s.workspace.links != format
                            || s.workspace.attachment_folder != folder
                        {
                            return false;
                        }
                        if tab.n.rev != rev {
                            if !tab.local_saves.connects(&rev, &tab.n.rev)
                                || tab.n.text != text.as_ref()
                            {
                                return false;
                            }
                            rev.clone_from(&tab.n.rev);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !current {
                    source = None;
                }
            }
            let (copy, path, rev, text, range) = cx
                .background_executor()
                .spawn(async move {
                    let copy = source.map(|source| match source {
                        Source::Clipboard(bytes) => v
                            .prepare_picture(&path, &rev, &text, range.clone(), bytes)
                            .map(Prepared::Picture),
                        Source::Files(paths) => v
                            .prepare_attachments(&path, &rev, &text, range.clone(), paths)
                            .map(Prepared::Files),
                        Source::Picker | Source::ClipboardFiles(_) => unreachable!(),
                    });
                    (copy, path, rev, text, range)
                })
                .await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |s, cx| {
                    let Some(tab) = s.tabs.iter().find(|t| t.e == editor) else {
                        return;
                    };
                    if !tab.picture_paste.task.ptr_eq(&Arc::downgrade(&ticket)) {
                        return;
                    }
                    let Some(copy) = copy else {
                        if let Some(t) = s.tabs.iter_mut().find(|t| t.e == editor) {
                            t.picture_paste.task = Weak::new();
                        }
                        s.status = lang
                            .text("Выбор файлов отменён", "File selection cancelled")
                            .into();
                        cx.notify();
                        return;
                    };
                    let active = if detached {
                        tab.in_window(window) && popout::selected_editor(s, w, cx, id)
                    } else {
                        tab.popout.is_none()
                            && s.tabs.get(s.active).is_some_and(|t| t.e == editor)
                            && !s.preview()
                            && !s.special_view()
                            && s.graph.is_none()
                            && !s.mcp_dialog_open()
                    };
                    let e = editor.read(cx);
                    let valid = active
                        && !tab.opening
                        && tab.n.path == path
                        && session.ptr_eq(&Arc::downgrade(&s.vault_session))
                        && (tab.n.rev == rev
                            || (matches!(&copy, Ok(Prepared::Files(_)))
                                && tab.local_saves.connects(&rev, &tab.n.rev)
                                && tab.n.text == text.as_ref()))
                        && tab.conflict.is_none()
                        && s.workspace.links == format
                        && s.workspace.attachment_folder == folder
                        && s.review.is_none()
                        && s.move_progress.is_none()
                        && e.focus_handle(cx).is_focused(w)
                        && e.can_replace_exact_range(&range)
                        && e.selection_epoch() == epoch
                        && e.selections() == selections
                        && e.value() == text;
                    let current_revision = tab.n.rev.clone();
                    let mut warning = None;
                    let result = if !valid {
                        Err(lang
                            .text(
                                "Место вставки изменилось, операция отменена",
                                "Insertion point changed, operation cancelled",
                            )
                            .into())
                    } else {
                        let outcome = copy.and_then(|prepared| match prepared {
                            Prepared::Picture(p) => {
                                let (name, link) = Arc::make_mut(&mut s.v)
                                    .commit_picture_in(p, format, &folder)?;
                                if !editor
                                    .update(cx, |e, cx| e.replace_exact_edit(range, link, w, cx))
                                {
                                    s.refresh(cx);
                                    return Err(format!(
                                        "Файл {name} создан, но редактор отклонил ссылку"
                                    ));
                                }
                                Ok(vec![name])
                            }
                            Prepared::Files(files) => Arc::make_mut(&mut s.v).commit_attachments(
                                files,
                                &current_revision,
                                format,
                                &folder,
                                |links| {
                                    editor.update(cx, |e, cx| {
                                        e.replace_exact_edit(range, links, w, cx)
                                    })
                                },
                            ),
                        });
                        if outcome.is_ok() {
                            s.refresh(cx);
                            s.preview_draft(&editor, cx);
                            if !s.checkpoint(cx) {
                                let message = lang.text(
                                    "Ссылка вставлена, проверьте сохранение черновиков",
                                    "Link inserted, check draft saving",
                                );
                                warning = Some(format!("{message} · {}", s.status));
                            }
                        }
                        outcome
                    };
                    s.status = match &result {
                        Ok(_) if warning.is_some() => warning.clone().unwrap(),
                        Ok(names) if names.len() == 1 => {
                            crate::hotkeys::link_inserted(lang, &names[0])
                        }
                        Ok(names) => format!(
                            "{} · {}",
                            lang.text("Вложений добавлено", "Attachments inserted"),
                            names.len()
                        ),
                        Err(message) => {
                            if detached {
                                popout::picture_paste_error(id, message.clone(), w, cx);
                            }
                            message.clone()
                        }
                    };
                    if let Some(t) = s.tabs.iter_mut().find(|t| t.e == editor) {
                        t.picture_paste.task = Weak::new();
                        t.picture_paste.result = Some(result);
                        t.picture_paste.warning = warning;
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Ok(())
    }
}
