use super::*;

const BATCH: usize = 32;

impl Snapshot {
    pub(super) fn visible_candidates(&self) -> &[(String, String)] {
        &self.candidates
            [self.candidate_start..self.candidates.len().min(self.candidate_start + BATCH)]
    }

    pub(super) fn has_next_candidates(&self) -> bool {
        self.more_candidates || self.candidates.len() > self.candidate_start + BATCH
    }
}

impl Desk {
    /// A review may open before the next tree scan. Restart on a new index,
    /// without dropping the comparison, page position or in-flight draft.
    pub(crate) fn search_reconnect(&mut self, cx: &mut Context<Self>) {
        if let Some(input) = self
            .review
            .as_ref()
            .and_then(|r| r.picker.as_ref())
            .map(|p| p.input.clone())
        {
            self.update_alternates(&input, cx);
        }
        let Some(review) = self.review.as_mut() else {
            return;
        };
        let Some(data) = review.data.as_mut() else {
            return;
        };
        data.searching = None;
        data.candidates.clear();
        data.candidate_start = 0;
        data.more_candidates = false;
        data.update_layouts = false;
        data.layout_impact = Default::default();
        data.reconnect_choice = None;
        if review.saving || review.written || self.v.contains_note(&data.base.path) {
            return;
        }
        if let Some(path) = &review.alternate {
            if data.exact_alternate
                && self.v.contains_note(path)
                && let Ok(revision) = &data.disk
            {
                data.candidates.push((path.clone(), revision.clone()));
            }
        } else if data.disk.is_err() {
            self.fetch_candidates(cx);
        }
    }

    pub(super) fn page_candidates(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let Some(r) = &mut self.review else {
            return false;
        };
        if r.saving
            || r.written
            || r.preparing
            || r.preview.is_some()
            || r.history.is_some()
            || r.picker.is_some()
            || r.alternate.is_some()
        {
            return false;
        }
        let Some(d) = &mut r.data else { return false };
        if d.searching.is_some() || d.reconnect_choice.is_some() {
            return false;
        }
        if !forward && d.candidate_start >= BATCH {
            d.candidate_start -= BATCH;
        } else if forward && d.candidate_start + BATCH < d.candidates.len() {
            d.candidate_start += BATCH;
        } else if forward && d.more_candidates {
            self.fetch_candidates(cx);
        } else {
            return false;
        }
        cx.notify();
        true
    }

    fn fetch_candidates(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.review.as_mut().and_then(|r| r.data.as_mut()) else {
            return;
        };
        let after = data.candidates.last().map(|(p, _)| p.clone());
        let base = data.base.clone();
        let vault = self.v.clone();
        let owner = Arc::new(());
        let ticket = Arc::downgrade(&owner);
        let cancel = ticket.clone();
        data.searching = Some(owner);
        let job = cx.background_executor().spawn(async move {
            vault.reconnect_candidates(&base, after.as_deref(), BATCH + 1, || {
                cancel.strong_count() == 0
            })
        });
        cx.spawn(async move |this, cx| {
            let candidates = job.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(data) = s.review.as_mut().and_then(|r| r.data.as_mut())
                    && data
                        .searching
                        .as_ref()
                        .is_some_and(|owner| ticket.ptr_eq(&Arc::downgrade(owner)))
                {
                    data.more_candidates = candidates.len() > BATCH;
                    if !candidates.is_empty() {
                        data.candidate_start = data.candidates.len();
                        data.candidates.extend(candidates.into_iter().take(BATCH));
                    }
                    data.searching = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn reconnect_choices(
        &self,
        review: &Review,
        data: &Snapshot,
        cx: &Context<Self>,
    ) -> AnyElement {
        let dirty = data.local.as_ref() != data.base.text;
        let fill = self.panel_active();
        if let Some(index) = data.reconnect_choice
            && let Some((path, revision)) = data.candidates.get(index)
        {
            let path = path.clone();
            let revision = revision.clone();
            let request = Arc::downgrade(&review.request);
            let cancel = request.clone();
            let expected = data.layout_impact.clone();
            let update = data.update_layouts;
            let toggle = request.clone();
            let mut labels = expected.named.clone();
            if expected.last {
                labels.insert(0, "Последний сеанс".into());
            }
            if expected.recent {
                labels.insert(0, "Недавние файлы".into());
            }
            let available = !labels.is_empty() && expected.warning.is_none();
            return div()
                .flex_none()
                .child(if dirty {
                    "Перенести правки и возобновить автосохранение в этом файле?"
                } else {
                    "Привязать редактор к этому файлу?"
                })
                .child(
                    div()
                        .id("reconnect-confirm-path")
                        .max_h(px(80.))
                        .overflow_scroll()
                        .child(path.clone())
                        .when(available, |el| el.child(div().child(labels.join(", "))))
                        .when_some(expected.warning.clone(), |el, e| {
                            el.child(div().child(format!("Раскладки недоступны. {e}")))
                        }),
                )
                .when(available, |el| {
                    el.child(
                        div()
                            .id("update-reconnect-layouts")
                            .cursor_pointer()
                            .child(if update {
                                "☑ Обновить пути в перечисленных раскладках и списках"
                            } else {
                                "☐ Обновить пути в перечисленных раскладках и списках"
                            })
                            .on_click(cx.listener(move |s, _: &ClickEvent, _, cx| {
                                if let Some(r) = &mut s.review
                                    && toggle.ptr_eq(&Arc::downgrade(&r.request))
                                    && let Some(d) = &mut r.data
                                    && d.reconnect_choice == Some(index)
                                {
                                    d.update_layouts = !d.update_layouts;
                                    cx.notify();
                                }
                            })),
                    )
                })
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            div()
                                .id("cancel-reconnect")
                                .cursor_pointer()
                                .px_2()
                                .py_1()
                                .child("К списку")
                                .on_click(cx.listener(move |s, _: &ClickEvent, _, cx| {
                                    if let Some(r) = &mut s.review
                                        && cancel.ptr_eq(&Arc::downgrade(&r.request))
                                        && let Some(d) = &mut r.data
                                    {
                                        d.reconnect_choice = None;
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id("confirm-reconnect")
                                .cursor_pointer()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(fill)
                                .child(if dirty {
                                    "Привязать и сохранять"
                                } else {
                                    "Привязать"
                                })
                                .on_click(cx.listener(move |s, _: &ClickEvent, w, cx| {
                                    if !s.review.as_ref().is_some_and(|r| {
                                        request.ptr_eq(&Arc::downgrade(&r.request))
                                            && r.data.as_ref().is_some_and(|d| {
                                                d.reconnect_choice == Some(index)
                                                    && d.update_layouts == update
                                                    && d.layout_impact == expected
                                            })
                                    }) {
                                        return;
                                    }
                                    if let Err(message) =
                                        s.reconnect_editor(&path, &revision, dirty, update, w, cx)
                                    {
                                        if let Some(r) = &mut s.review {
                                            r.notice = message;
                                        }
                                        cx.notify();
                                    }
                                })),
                        ),
                )
                .into_any_element();
        }
        let mut choices = div()
            .id(("reconnect-paths", data.candidate_start))
            .max_h(px(100.))
            .overflow_scroll();
        for (row, (path, revision)) in data.visible_candidates().iter().enumerate() {
            let index = data.candidate_start + row;
            let path = path.clone();
            let revision = revision.clone();
            let request = Arc::downgrade(&review.request);
            choices = choices.child(
                div()
                    .id(("reconnect-note", index))
                    .cursor_pointer()
                    .rounded_sm()
                    .px_2()
                    .py_1()
                    .hover(move |d| d.bg(fill))
                    .child(format!("Выбрать {path}"))
                    .on_click(cx.listener(move |s, _: &ClickEvent, _, cx| {
                        if !s
                            .review
                            .as_ref()
                            .is_some_and(|r| request.ptr_eq(&Arc::downgrade(&r.request)))
                        {
                            return;
                        }
                        if s.review
                            .as_ref()
                            .and_then(|r| r.data.as_ref())
                            .filter(|d| {
                                d.searching.is_none()
                                    && d.reconnect_choice.is_none()
                                    && d.candidate_start + row == index
                            })
                            .and_then(|d| d.candidates.get(index))
                            .is_some_and(|(p, rev)| *p == path && *rev == revision)
                        {
                            s.select_reconnect(Some(index));
                            cx.notify();
                        }
                    })),
            );
        }
        div()
            .flex_none()
            .child("Содержимое совпадает с исходным файлом. Проверьте путь, это может быть копия.")
            .when(dirty, |d| {
                d.child("Внимание! Автосохранение запишет правки в выбранный файл.")
            })
            .when(
                data.candidate_start > 0 || data.has_next_candidates(),
                |d| {
                    let start = data.candidate_start;
                    let mut nav = div().flex().gap_2().items_center().child(format!(
                        "Совпадения {}–{}",
                        start + 1,
                        start + data.visible_candidates().len()
                    ));
                    for (forward, enabled, title) in [
                        (false, start > 0, "← Назад"),
                        (true, data.has_next_candidates(), "Далее →"),
                    ] {
                        if !enabled {
                            continue;
                        }
                        let request = Arc::downgrade(&review.request);
                        nav = nav.child(
                            div()
                                .id(("reconnect-page", forward as usize))
                                .cursor_pointer()
                                .px_2()
                                .rounded_sm()
                                .hover(move |el| el.bg(fill))
                                .child(title)
                                .on_click(cx.listener(move |s, _: &ClickEvent, _, cx| {
                                    if s.review.as_ref().is_some_and(|r| {
                                        request.ptr_eq(&Arc::downgrade(&r.request))
                                            && r.data
                                                .as_ref()
                                                .is_some_and(|d| d.candidate_start == start)
                                    }) {
                                        s.page_candidates(forward, cx);
                                    }
                                })),
                        );
                    }
                    d.child(nav)
                },
            )
            .child(choices)
            .into_any_element()
    }

    pub(super) fn select_reconnect(&mut self, choice: Option<usize>) {
        let Some(d) = self.review.as_mut().and_then(|r| r.data.as_mut()) else {
            return;
        };
        d.reconnect_choice = choice;
        d.update_layouts = false;
        d.layout_impact = choice
            .and_then(|i| d.candidates.get(i))
            .map(|(path, _)| {
                crate::rename::LayoutImpact::for_moves(
                    &self.layouts,
                    &[(d.base.path.clone(), path.clone())],
                )
            })
            .unwrap_or_default();
    }

    pub(super) fn reconnect_editor(
        &mut self,
        path: &str,
        revision: &str,
        dirty: bool,
        update_layouts: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let stale = "Обновите сравнение и снова выберите путь";
        let r = self.review.as_ref().ok_or(stale)?;
        let data = r.data.as_ref().ok_or(stale)?;
        if r.picker.is_some()
            || r.alternate
                .as_ref()
                .is_some_and(|p| p != path || !data.exact_alternate)
            || r.saving
            || r.written
            || r.preparing
            || r.preview.is_some()
            || r.history.is_some()
            || self.move_progress.is_some()
            || cx.has_active_drag()
            || self.pending_save.as_ref().is_some_and(|p| p.contains(r.id))
            || data.searching.is_some()
            || !data
                .visible_candidates()
                .iter()
                .any(|(p, rev)| p == path && rev == revision)
            || dirty != (data.local.as_ref() != data.base.text)
        {
            return Err(stale.into());
        }
        let old = data.base.path.clone();
        let moves = [(old.clone(), path.to_owned())];
        if (dirty || update_layouts || data.reconnect_choice.is_some())
            && data
                .reconnect_choice
                .and_then(|i| data.candidates.get(i))
                .is_none_or(|(p, rev)| p != path || rev != revision)
        {
            return Err(stale.into());
        }
        let layouts = if update_layouts {
            if crate::rename::LayoutImpact::for_moves(&self.layouts, &moves) != data.layout_impact {
                return Err(
                    "Раскладки изменились. Вернитесь к списку и выберите путь заново.".into(),
                );
            }
            Some(self.layouts.relocated_paths(&moves)?.ok_or(stale)?)
        } else {
            None
        };
        if self
            .tabs
            .iter()
            .any(|t| t.n.path == path && t.e.entity_id() != r.id)
            || self
                .linked_sources
                .values()
                .any(|t| t.n.path == path || t.n.path == old)
        {
            return Err("Закройте другое представление файла перед привязкой".into());
        }
        let index = self.verify_review(w, cx).ok_or(stale)?;
        let tab = &mut self.tabs[index];
        if tab.conflict.is_none() || tab.opening || tab.picture_paste.pending() {
            return Err(stale.into());
        }
        let next = self.v.reconnect_note(&tab.n, path, revision, dirty)?;
        let mut draft = None;
        if dirty {
            let local = tab.e.read(cx).value();
            self.v.preserve_buffer(&tab.n, &local, &mut tab.draft)?;
            self.v.preserve_buffer(&next, &local, &mut draft)?;
        }
        if let Some(layouts) = layouts {
            self.commit_layouts(layouts)?;
        }
        let tab = &mut self.tabs[index];
        // Keep the original recovery file. The editor and its undo stack stay alive.
        tab.n = next;
        tab.draft = draft;
        tab.local_saves = Default::default();
        tab.conflict = None;
        self.sweep.pending.remove(&tab.e.entity_id());
        self.wiki.pairs.remove(&tab.e.entity_id());
        if self.active == index {
            self.wiki.popup = None;
            self.wiki.dirty = None;
        }
        if let Some(tags) = &mut self.tags {
            tags.update_note(&tab.n);
        }
        self.review = None;
        let saved = if update_layouts {
            " Раскладки обновлены."
        } else {
            ""
        };
        let warning = self.remap_open_paths(&moves, false, cx);
        self.refresh_after_move(&moves, w, cx);
        self.status =
            format!("Редактор привязан к {path}.{saved} Ссылки в заметках не изменены{warning}");
        cx.notify();
        Ok(())
    }
}
