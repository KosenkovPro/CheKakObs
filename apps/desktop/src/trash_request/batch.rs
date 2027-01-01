use super::*;
use std::collections::BTreeSet;

#[derive(Clone)]
pub(crate) struct Request {
    pub(crate) plan: Option<vault::Result<Arc<vault::TreeTrashPlan>>>,
    origin: std::sync::Weak<Vault>,
    pub(crate) mixed: bool,
    pub(crate) folder: bool,
    paths: Arc<BTreeSet<String>>,
}

impl Request {
    pub(super) fn ready(&self, d: &Desk) -> bool {
        self.plan.as_ref().is_some_and(Result::is_ok)
            && self.origin.ptr_eq(&Arc::downgrade(&d.v))
            && d.can_review_trash_set(&self.paths)
            && (!self.folder
                || self
                    .plan
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .is_some_and(|plan| {
                        let open = d.file_items();
                        plan.entries().all(|(p, _, _, _)| {
                            p.ends_with('/')
                                || !(d.files_out.contains_key(p)
                                    || d.file_openings.contains_key(p)
                                    || d.media_out.contains_key(p)
                                    || d.audio.current_path() == Some(p)
                                    || d.zoom.as_deref() == Some(p)
                                    || d.has_video_path(p)
                                    || d.grid.file(p).is_some()
                                    || d.grid.contains(p)
                                    || open.iter().any(|(path, _)| *path == p))
                        })
                    }))
    }

    pub(crate) fn prompt(&self, valid: bool, lang: vault::UiLanguage) -> (String, &'static str) {
        let message = match &self.plan {
            None => lang
                .text("Проверяем файлы…", "Checking files…")
                .to_owned(),
            Some(Err(e)) => e.clone(),
            Some(Ok(_)) if !valid => lang
                .text(
                    "Список изменился или файл занят. Повторите запрос.",
                    "List changed or file busy. Request again.",
                )
                .to_owned(),
            Some(Ok(plan)) if self.folder => format!("{} · {}. {}",lang.text("Переместить папку в .trash?", "Move folder to .trash?"),plan.entries().len(),lang.text("Структура сохранится. Ссылки не изменятся.","Folder structure will be preserved. Links will stay unchanged.")),
            Some(Ok(_)) if self.mixed => format!("{} · {}. {}",lang.text("Удалить выбранные файлы?", "Remove selected files?"),self.paths.len(),
                lang.text("Заметки попадут в корзину, вложения — в восстановление файлов. Ссылки не изменятся.",
                "Notes go to Trash and attachments to File recovery. Links will stay unchanged.")),
            Some(Ok(_)) if self.paths.len() == 1 => format!(
                "{} «{}»? {}",
                lang.text("Переместить в корзину", "Move to trash"),
                self.paths.first().unwrap(),
                lang.text("Ссылки останутся без изменений.", "Links will stay unchanged.")
            ),
            Some(Ok(_)) => format!(
                "{} · {}. {}",
                lang.text("Переместить в корзину", "Move to trash"),
                self.paths.len(),
                lang.text(
                    "Ссылки останутся без изменений.",
                    "Links will stay unchanged."
                )
            ),
        };
        (
            message,
            if self.mixed {
                lang.text("Удалить с копией", "Archive and remove")
            } else {
                lang.text("В корзину", "Move to trash")
            },
        )
    }

    pub(crate) fn list(&self, lang: vault::UiLanguage) -> impl IntoElement {
        let plan = self.plan.as_ref().and_then(|p| p.as_ref().ok()).cloned();
        let count = plan.as_ref().map_or(0, |p| p.entries().len());
        uniform_list(
            "batch-trash-paths",
            count,
            move |range: std::ops::Range<usize>, _, _| {
                let Some(plan) = &plan else { return Vec::new() };
                plan.entries()
                    .skip(range.start)
                    .take(range.len())
                    .enumerate()
                    .map(|(i, (path, _, _, media))| {
                        let name = format!(
                            "{} · {path}",
                            if media {
                                lang.text("Восстановление файлов", "File recovery")
                            } else {
                                lang.text("Корзина", "Trash")
                            }
                        );
                        div()
                            .id(("batch-trash-path", range.start + i))
                            .h(px(24.))
                            .text_sm()
                            .truncate()
                            .child(name.clone())
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(name.clone()).build(w, cx)
                            })
                    })
                    .collect::<Vec<_>>()
            },
        )
        .h(px(count.min(6) as f32 * 24.))
        .w_full()
    }
}

impl TrashRequest {
    pub(crate) fn batch(&self) -> Option<&Request> {
        if let Source::Batch(b) = &self.source {
            Some(b)
        } else {
            None
        }
    }
}

impl Desk {
    pub(crate) fn can_trash_notes(&self, paths: &BTreeSet<String>) -> bool {
        paths.iter().all(|p| self.v.contains_note(p)) && self.can_trash_files(paths)
    }

    pub(crate) fn can_request_folder_trash(
        &self,
        path: &str,
        selection: &BTreeSet<String>,
    ) -> bool {
        !(selection.len() > 1 && selection.contains(path)) && self.can_trash_folder(path)
    }

    fn can_trash_folder(&self, path: &str) -> bool {
        self.workspace.files_enabled
            && path.ends_with('/')
            && self.v.movable_entry(path)
            && !self
                .tabs
                .iter()
                .chain(self.linked_sources.values())
                .any(|t| t.n.path.starts_with(path))
    }

    pub(crate) fn can_trash_files(&self, paths: &BTreeSet<String>) -> bool {
        if paths.len() == 1 {
            return paths
                .first()
                .is_some_and(|path| self.can_trash_folder(path));
        }
        self.workspace.files_enabled
            && paths.len() > 1
            && paths.iter().all(|p| {
                (self.v.contains_note(p) || self.can_review_attachment(p, false))
                    && !p.chars().any(char::is_control)
            })
            && !self
                .tabs
                .iter()
                .chain(self.linked_sources.values())
                .any(|t| paths.contains(&t.n.path))
    }

    fn can_review_trash_set(&self, paths: &BTreeSet<String>) -> bool {
        if paths.len() == 1
            && let Some(path) = paths.first().filter(|p| self.v.contains_note(p))
        {
            return self.workspace.files_enabled
                && !path.chars().any(char::is_control)
                && !self
                    .tabs
                    .iter()
                    .chain(self.linked_sources.values())
                    .any(|t| t.n.path == *path);
        }
        self.can_trash_files(paths)
    }

    pub(crate) fn review_selected_trash(&mut self, cx: &mut Context<Self>) {
        if self
            .paths
            .iter()
            .filter(|p| self.selection.files.contains(*p))
            .count()
            != self.selection.files.len()
            || self
                .request_batch_trash(self.selection.files.clone(), cx)
                .is_err()
        {
            self.status = self
                .appearance
                .language
                .text(
                    "Выберите несколько видимых закрытых файлов",
                    "Choose several visible closed files",
                )
                .into();
            cx.notify();
        }
    }

    pub(crate) fn request_batch_trash(
        &mut self,
        paths: BTreeSet<String>,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || self.mcp_background_busy()
            || cx.has_active_drag()
            || !self.can_review_trash_set(&paths)
        {
            return Err(
                "Choose a closed note, folder or group of closed files and finish pending operations",
            );
        }
        let count = paths.len();
        let folder = count == 1 && paths.first().is_some_and(|p| p.ends_with('/'));
        let mixed = !folder && paths.iter().any(|p| !self.v.contains_note(p));
        let paths = Arc::new(paths);
        let stamp = Arc::new(());
        let ticket = Arc::downgrade(&stamp);
        let v = self.v.clone();
        self.deleting = Some(TrashRequest {
            path: String::new(),
            revision: String::new(),
            stamp,
            window: None,
            source: Source::Batch(Request {
                plan: None,
                mixed,
                folder,
                origin: Arc::downgrade(&v),
                paths: paths.clone(),
            }),
        });
        let cancel = ticket.clone();
        let job = cx.background_executor().spawn(async move {
            let cancelled = || cancel.strong_count() == 0;
            if count == 1 && !folder {
                vault::TreeTrashPlan::review_closed_note(&v, paths.first().unwrap(), cancelled)
            } else {
                vault::TreeTrashPlan::review(&v, &paths, cancelled)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |d, cx| {
                let Some(r) = d
                    .deleting
                    .as_mut()
                    .filter(|r| ticket.ptr_eq(&Arc::downgrade(&r.stamp)))
                else {
                    return;
                };
                let Source::Batch(batch) = &mut r.source else {
                    return;
                };
                if let Ok(plan) = &result {
                    r.revision = plan.revision().into();
                }
                batch.plan = Some(result.map(Arc::new));
                r.stamp = Arc::new(());
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        Ok(
            serde_json::json!({"dispatched":true,"panel":if folder {"folderTrash"} else if mixed {"treeTrash"} else {"noteTrash"},"count":count}),
        )
    }

    pub(super) fn confirm_batch_trash(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(r) = self.deleting.as_ref().filter(|r| r.current(self, cx)) else {
            return false;
        };
        let Some(Ok(plan)) = r.batch().and_then(|b| b.plan.as_ref()) else {
            return false;
        };
        let plan = plan.clone();
        match self.start_batch_trash(plan, cx) {
            Ok(()) => {
                self.deleting = None;
                self.selection = Default::default();
                cx.notify();
                true
            }
            Err(e) => {
                self.status = e;
                cx.notify();
                false
            }
        }
    }
}
