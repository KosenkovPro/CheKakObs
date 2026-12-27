use super::*;
use std::sync::Weak;

#[derive(Default)]
pub(super) struct PasteState {
    pub(super) sequence: u64,
    task: Weak<()>,
    result: Option<vault::Result<String>>,
}

impl PasteState {
    pub(super) fn pending(&self) -> bool {
        self.task.strong_count() > 0
    }

    pub(super) fn snapshot(&self) -> serde_json::Value {
        let (state, path, error) = match &self.result {
            Some(Ok(path)) => ("inserted", Some(path), None),
            Some(Err(message)) => ("failed", None, Some(message)),
            None if self.pending() => ("pending", None, None),
            None if self.sequence != 0 => ("cancelled", None, None),
            None => ("idle", None, None),
        };
        serde_json::json!({"sequence":self.sequence,"state":state,"path":path,"error":error})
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
        if t.picture_paste.pending() {
            return Err("Дождитесь вставки предыдущего изображения".into());
        }
        let editor = t.e.clone();
        let e = editor.read(cx);
        let selections = e.selections();
        let [(range, _)] = selections.as_slice() else {
            return Err("Оставьте одно место вставки изображения".into());
        };
        if t.opening || t.conflict.is_some() || !e.can_replace_exact_range(range) {
            return Err("Вставка изображения сейчас недоступна".into());
        }
        let range = range.clone();
        let text = e.value();
        let path = t.n.path.clone();
        let rev = t.n.rev.clone();
        let format = self.workspace.links;
        let folder = self.workspace.attachment_folder.clone();
        let v = self.v.clone();
        let ticket = Arc::new(());
        t.picture_paste = PasteState {
            sequence: t.picture_paste.sequence.wrapping_add(1),
            task: Arc::downgrade(&ticket),
            result: None,
        };
        editor.update(cx, |e, cx| e.focus(w, cx));
        self.status = "Подготовка изображения…".into();
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let copy = v.prepare_picture(&path, &rev, &text, range.clone(), image.bytes);
            (copy, path, rev, text, range)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (copy, path, rev, text, range) = job.await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |s, cx| {
                    let Some(tab) = s.tabs.iter().find(|t| t.e == editor) else {
                        return;
                    };
                    if !tab.picture_paste.task.ptr_eq(&Arc::downgrade(&ticket)) {
                        return;
                    }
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
                        && tab.n.rev == rev
                        && tab.conflict.is_none()
                        && s.workspace.links == format
                        && s.workspace.attachment_folder == folder
                        && s.review.is_none()
                        && s.move_progress.is_none()
                        && e.focus_handle(cx).is_focused(w)
                        && e.can_replace_exact_range(&range)
                        && e.selections() == selections
                        && e.value() == text;
                    let result = if !valid {
                        Err("Место вставки изменилось · изображение не вставлено".into())
                    } else {
                        copy.and_then(|p| {
                            Arc::make_mut(&mut s.v).commit_picture_in(p, format, &folder)
                        })
                        .and_then(|(name, link)| {
                            let ok =
                                editor.update(cx, |e, cx| e.replace_exact_edit(range, link, w, cx));
                            s.refresh(cx);
                            if !ok {
                                return Err(format!(
                                    "Файл {name} создан, но редактор отклонил ссылку"
                                ));
                            }
                            s.preview_draft(&editor, cx);
                            s.checkpoint(cx);
                            Ok(name)
                        })
                    };
                    s.status = match &result {
                        Ok(name) => format!("{name} · Ctrl+Z отменяет вставку ссылки"),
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
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        Ok(())
    }
}
