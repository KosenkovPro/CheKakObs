use super::*;

impl Desk {
    pub(crate) fn begin_conflict_write(
        &mut self,
        index: usize,
        merge: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = self.check_recovery_write() {
            if let Some(r) = &mut self.review {
                r.notice = e.clone();
            }
            self.status = e;
            cx.notify();
            return;
        }
        let tab = &mut self.tabs[index];
        let editor_id = tab.e.entity_id();
        let popout = tab.popout;
        let alternate = self.review.as_ref().and_then(|r| r.alternate.clone());
        let mut adjusted = false;
        let (base, local, merge_input, expected, token) = if let Some(r) = &mut self.review {
            if r.saving || r.written || r.id != editor_id || r.picker.is_some() {
                return;
            }
            let Some(data) = &r.data else { return };
            if !merge && (r.preview.is_some() || r.preparing) {
                return;
            }
            if alternate.is_some() && data.disk_format.is_err() {
                return;
            }
            let input = if merge {
                if data.links.is_some() {
                    if !data.writable_preview(&self.v) {
                        r.notice = "Список файлов изменился. Повторите предпросмотр ссылок.".into();
                        cx.notify();
                        return;
                    }
                    adjusted = true;
                }
                let (Some(target), Ok(_)) = (r.preview.clone(), &data.disk) else {
                    return;
                };
                if !tab.e.read(cx).is_editable() {
                    r.notice = "Проверьте доступность редактора".into();
                    return;
                }
                if let Some(window) = popout.filter(|h| *h != w.window_handle())
                    && window.update(cx, |_, _, _| ()).is_err()
                {
                    r.notice = "Окно редактора недоступно".into();
                    return;
                }
                Some(target)
            } else {
                None
            };
            r.request = Arc::new(());
            r.saving = true;
            r.preparing = false;
            r.notice.clear();
            (
                data.base.clone(),
                data.local.clone(),
                input,
                Some(data.disk.clone()),
                Some(Arc::downgrade(&r.request)),
            )
        } else {
            if merge {
                return;
            }
            (
                Arc::new(tab.n.clone()),
                tab.e.read(cx).value(),
                None,
                None,
                None,
            )
        };
        let layout = self.window_epoch.clone();
        // Detach the approved checkpoint. New input can only get a new slot.
        let mut slot = tab.draft.take();
        let job = self.start_prepared_recovery(
            move |v| {
                // Only a reviewed copy depends on the state of the disk side.
                // Validate after staging and before publication, on this worker.
                let mut stale = false;
                let result = (|| {
                    if adjusted && v.rescan(&[])?.is_some() {
                        return Err("Дерево изменилось. Обновите сравнение и пересчитайте ссылки.".into());
                    }
                    let text = if let Some(target) = &merge_input {
                        v.preserve_buffer(&base, &local, &mut slot)?;
                        target
                    } else {
                        &local
                    };
                    let copy = match (&expected, &alternate) {
                        (Some(Ok(revision)), Some(destination)) => {
                            v.reviewed_moved_copy(&base, text, destination, revision)?
                        }
                        (_, Some(_)) => return Err("Проверьте выбранный файл".into()),
                        (Some(disk), None) => v.reviewed_copy(&base, text, disk)?,
                        (None, None) => Some(v.conflict_copy(&base, text)?),
                    };
                    let Some(copy) = copy else {
                        stale = true;
                        return Err("Версия на диске изменилась. Проверьте сравнение.".to_owned());
                    };
                    Ok((copy.path.clone(), Some(copy)))
                })()
                .map_err(|mut error| {
                    // Local rescue must still work with an unavailable draft directory.
                    if !merge && let Err(e) = v.preserve_buffer(&base, &local, &mut slot) {
                        error.push_str(&format!(" · Не удалось подтвердить черновик · {e}"));
                    }
                    error
                });
                (result, (slot, base, local, stale))
            },
            cx,
        );
        let job = match job {
            Ok(job) => job,
            Err(e) => {
                if let Some(r) = self.review.as_mut() {
                    r.saving = false;
                    r.notice = e;
                }
                return;
            }
        };
        let window = w.window_handle();
        cx.spawn(async move |this, cx| {
            let Some((result, (mut slot, base, local, stale))) = job.await else {
                return;
            };
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |d, cx| {
                    let index = d.tabs.iter().position(|t| {
                        t.e.entity_id() == editor_id
                            && t.n.path == base.path
                            && t.n.rev == base.rev
                            && t.conflict.is_some()
                    });
                    // Closing the comparison must not bypass protection of
                    // committed input that arrived after the worker started.
                    let mut changed = false;
                    if let Some(i) = index {
                        let tab = &mut d.tabs[i];
                        let ed = tab.e.read(cx);
                        let text = if ed.is_composing() {
                            ed.committed_text()
                        } else {
                            ed.text()
                        };
                        let edited = text != local.as_ref();
                        changed = ed.is_composing() || edited;
                        if edited {
                            if let Err(e) =
                                d.v.preserve_buffer(&tab.n, &text.to_string(), &mut tab.draft)
                            {
                                let warning =
                                    format!("Не удалось сохранить новые правки в черновике · {e}");
                                tab.conflict = Some(warning.clone());
                                d.status.push_str(&format!(" · {warning}"));
                            } else {
                                d.status
                                    .push_str(" · Новые правки сохранены в отдельном черновике");
                            }
                        } else if result.is_err() && tab.draft.is_none() {
                            tab.draft = slot.take();
                        }
                    }
                    cx.notify();
                    match (&token, &mut d.review) {
                        (Some(token), Some(r))
                            if r.saving && token.ptr_eq(&Arc::downgrade(&r.request)) =>
                        {
                            r.saving = false;
                            r.request = Arc::new(());
                            r.written = result.is_ok();
                            r.notice = d.status.clone();
                        }
                        (None, None) => {}
                        _ => return,
                    }
                    if changed || !Arc::ptr_eq(&layout, &d.window_epoch) {
                        return;
                    }
                    if stale && index.is_some() {
                        d.refresh_stale_review(w, cx);
                        return;
                    }
                    let (Some(i), Ok((path, Some(copy)))) = (index, result) else {
                        return;
                    };
                    let tab = &mut d.tabs[i];
                    if tab.opening || tab.popout != popout {
                        return;
                    }
                    if merge {
                        if let Err(reason) = tab.apply_merge(&copy, &local, w, cx) {
                            d.status = format!("Создана копия «{path}». {reason}");
                            if let Some(r) = &mut d.review {
                                r.notice = d.status.clone();
                            }
                            return;
                        }
                    } else {
                        // Only discard checkpoints after both the write and the
                        // unchanged editor have been confirmed.
                        let extra = tab.draft.take();
                        let v = d.v.clone();
                        let revision = copy.rev.clone();
                        cx.background_executor()
                            .spawn(async move {
                                for draft in slot.into_iter().chain(extra) {
                                    let _ =
                                        v.discard_copied_draft(draft, &base.path, &path, &revision);
                                }
                            })
                            .detach();
                    }
                    d.attach_conflict_copy(i, copy, merge, w, cx);
                });
            });
        })
        .detach();
    }
}

impl Tab {
    fn apply_merge(
        &mut self,
        copy: &Note,
        local: &str,
        w: &mut Window,
        cx: &mut App,
    ) -> vault::Result<()> {
        let window = self.popout;
        let mut apply = |win: &mut Window, app: &mut App| {
            let editor = self.e.read(app);
            if !editor.is_editable() || editor.is_composing() || editor.value().as_ref() != local {
                return Err("Редактор изменился. Текущие правки сохранены в редакторе.".into());
            }
            let len = editor.text().len();
            // The original checkpoint stays in the archive, including when
            // another automatic checkpoint was made while the worker ran.
            self.draft = None;
            let applied = self.e.update(app, |ed, cx| {
                ed.replace_exact_edit(0..len, copy.text.clone(), win, cx)
            });
            if !applied || self.e.read(app).text() != copy.text.as_str() {
                return Err(
                    "Редактор не принял объединённый текст. Локальная версия в черновиках.".into(),
                );
            }
            Ok(())
        };
        if let Some(h) = window.filter(|h| *h != w.window_handle()) {
            h.update(cx, |_, other, cx| apply(other, cx))
                .map_err(|_| "Окно редактора недоступно".to_string())?
        } else {
            apply(w, cx)
        }
    }
}
