use super::*;

const BATCH: usize = 32;

impl Snapshot {
    // Compare the actual affected records, not just their names. Unrelated layout
    // edits are preserved when constructing the replacement from the current profile.
    fn affected_layouts(&self, layouts: &vault::Layouts) -> Option<Box<vault::Layouts>> {
        let impact = &self.layout_impact;
        if impact.warning.is_some() || (!impact.last && !impact.recent && impact.named.is_empty()) {
            return None;
        }
        let mut selected = Box::<vault::Layouts>::default();
        for name in &impact.named {
            selected
                .named
                .insert(name.clone(), layouts.named.get(name)?.clone());
        }
        if impact.last {
            selected.last = layouts.last.clone();
        }
        if impact.recent {
            selected.recent.clone_from(&layouts.recent);
        }
        Some(selected)
    }

    pub(super) fn layouts_current(&self, layouts: &vault::Layouts) -> bool {
        let Some(expected) = &self.reviewed_layouts else {
            return false;
        };
        let impact = &self.layout_impact;
        (!impact.last || expected.last == layouts.last)
            && (!impact.recent || expected.recent == layouts.recent)
            && expected
                .named
                .iter()
                .all(|(name, value)| layouts.named.get(name) == Some(value))
    }

    pub(super) fn advance_selection(&mut self) {
        self.reconnect_generation = self.reconnect_generation.wrapping_add(1);
    }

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
        data.advance_selection();
        data.reviewed_layouts = None;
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
        } else if data.original_absent {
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
            d.advance_selection();
            d.candidate_start -= BATCH;
        } else if forward && d.candidate_start + BATCH < d.candidates.len() {
            d.advance_selection();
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
        data.advance_selection();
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
        let generation = data.reconnect_generation;
        let lang = self.appearance.language;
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
                labels.insert(0, lang.text("Последний сеанс", "Last session").into());
            }
            if expected.recent {
                labels.insert(0, lang.text("Недавние файлы", "Recent files").into());
            }
            let available = data.reviewed_layouts.is_some();
            let changed = available && !data.layouts_current(&self.layouts);
            return div()
                .flex_none()
                .child(if dirty {
                    lang.text(
                        "Перенести правки и возобновить автосохранение в этом файле?",
                        "Move your edits here and resume autosaving to this file?",
                    )
                } else {
                    lang.text(
                        "Привязать редактор к этому файлу?",
                        "Reconnect the editor to this file?",
                    )
                })
                .child(
                    div()
                        .id("reconnect-confirm-path")
                        .max_h(px(80.))
                        .overflow_scroll()
                        .child(path.clone())
                        .when(available, |el| el.child(div().child(labels.join(", "))))
                        .when_some(expected.warning.clone(), |el, e| {
                            el.child(div().child(format!(
                                "{} {e}",
                                lang.text("Раскладки недоступны.", "Workspaces unavailable.")
                            )))
                        }),
                )
                .when(changed, |el| {
                    el.child(lang.text(
                        "Раскладки изменились. Выберите файл заново для обновления путей.",
                        "Workspaces changed. Select the file again to update paths.",
                    ))
                })
                .when(available && (!changed || update), |el| {
                    el.child(
                        div()
                            .id("update-reconnect-layouts")
                            .cursor_pointer()
                            .child(if update {
                                lang.text(
                                    "☑ Обновить пути в перечисленных раскладках и списках",
                                    "☑ Update paths in the listed workspaces and lists",
                                )
                            } else {
                                lang.text(
                                    "☐ Обновить пути в перечисленных раскладках и списках",
                                    "☐ Update paths in the listed workspaces and lists",
                                )
                            })
                            .on_click(cx.listener(move |s, _: &ClickEvent, _, cx| {
                                if let Some(r) = &mut s.review
                                    && toggle.ptr_eq(&Arc::downgrade(&r.request))
                                    && let Some(d) = &mut r.data
                                    && d.reconnect_generation == generation
                                    && d.reconnect_choice == Some(index)
                                    && (d.update_layouts || d.layouts_current(&s.layouts))
                                {
                                    d.advance_selection();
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
                                .child(lang.text("К списку", "Back to list"))
                                .on_click(cx.listener(move |s, _: &ClickEvent, _, cx| {
                                    if let Some(r) = &mut s.review
                                        && cancel.ptr_eq(&Arc::downgrade(&r.request))
                                        && let Some(d) = &r.data
                                        && d.reconnect_generation == generation
                                        && d.reconnect_choice == Some(index)
                                    {
                                        s.select_reconnect(None);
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
                                    lang.text("Привязать и сохранять", "Reconnect and autosave")
                                } else {
                                    lang.text("Привязать", "Reconnect")
                                })
                                .on_click(cx.listener(move |s, _: &ClickEvent, w, cx| {
                                    if !s.review.as_ref().is_some_and(|r| {
                                        request.ptr_eq(&Arc::downgrade(&r.request))
                                            && r.data.as_ref().is_some_and(|d| {
                                                d.reconnect_generation == generation
                                                    && d.reconnect_choice == Some(index)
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
                    .child(format!("{} {path}", lang.text("Выбрать", "Select")))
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
                                d.reconnect_generation == generation
                                    && d.searching.is_none()
                                    && d.reconnect_choice.is_none()
                                    && d.candidate_start + row == index
                            })
                            .and_then(|d| d.candidates.get(index))
                            .is_some_and(|(p, rev)| *p == path && *rev == revision)
                        {
                            if !s.select_reconnect(Some(index))
                                && let Some(r) = &mut s.review
                            {
                                r.notice = lang.text(
                                    "Путь изменился или файл занят. Обновите сравнение.",
                                    "The path changed or the file is busy. Refresh the comparison.",
                                ).into();
                            }
                            cx.notify();
                        }
                    })),
            );
        }
        div()
            .flex_none()
            .child(lang.text("Содержимое совпадает с исходным файлом. Проверьте путь, это может быть копия.", "The contents match the original file. Check the path carefully. This may be a copy."))
            .when(dirty, |d| {
                d.child(lang.text("Внимание! Автосохранение запишет правки в выбранный файл.", "Warning! Autosave will write your edits to the selected file."))
            })
            .when(
                data.candidate_start > 0 || data.has_next_candidates(),
                |d| {
                    let start = data.candidate_start;
                    let mut nav = div().flex().gap_2().items_center().child(format!(
                        "{} {}–{}",lang.text("Совпадения","Matches"),
                        start + 1,
                        start + data.visible_candidates().len()
                    ));
                    for (forward, enabled, title) in [
                        (false, start > 0, lang.text("← Назад", "← Previous")),
                        (true, data.has_next_candidates(), lang.text("Далее →", "Next →")),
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
                                                .is_some_and(|d| d.reconnect_generation == generation && d.candidate_start == start)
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

    pub(super) fn select_reconnect(&mut self, choice: Option<usize>) -> bool {
        let Some(d) = self.review.as_mut().and_then(|r| r.data.as_mut()) else {
            return false;
        };
        if let Some(i) = choice {
            let Some((path, rev)) = d.candidates.get(i) else {
                return false;
            };
            if !self
                .v
                .review_is_current(&d.base.path, Some(path), &Ok(rev.clone()))
            {
                return false;
            }
        }
        d.advance_selection();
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
        d.reviewed_layouts = d.affected_layouts(&self.layouts);
        true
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
        let lang = self.appearance.language;
        let stale = lang.text(
            "Обновите сравнение и снова выберите путь",
            "Refresh the comparison and select the path again",
        );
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
            if !data.layouts_current(&self.layouts)
                || crate::rename::LayoutImpact::for_moves(&self.layouts, &moves)
                    != data.layout_impact
            {
                return Err(lang
                    .text(
                        "Раскладки изменились. Вернитесь к списку и выберите путь заново.",
                        "Workspaces changed. Return to the list and select the path again.",
                    )
                    .into());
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
            return Err(lang
                .text(
                    "Закройте другое представление файла перед привязкой",
                    "Close the other view of this file before reconnecting",
                )
                .into());
        }
        let index = self.verify_review(w, cx).ok_or(stale)?;
        let tab = &mut self.tabs[index];
        if tab.conflict.is_none() || tab.opening || tab.picture_paste.pending() {
            return Err(stale.into());
        }
        let mut draft = None;
        let draft_pins = if dirty {
            let next = self.v.reconnect_note(&tab.n, path, revision, true)?;
            let local = tab.e.read(cx).value();
            let original = self
                .v
                .preserve_buffer_pinned(&tab.n, &local, &mut tab.draft)?;
            let relocated = self.v.preserve_buffer_pinned(&next, &local, &mut draft)?;
            Some((original, relocated))
        } else {
            None
        };
        // Recheck after recovery I/O, then deny writers and renames while
        // committing the layouts and adopting the reviewed note on Windows.
        let (next, pin) = self.v.hold_reconnect(&tab.n, path, revision, dirty)?;
        if let Some((original, relocated)) = &draft_pins {
            original.verify()?;
            relocated.verify()?;
        }
        if let Some(layouts) = layouts {
            self.commit_layouts(layouts)?;
        }
        let tab = &mut self.tabs[index];
        // Keep the original recovery file. The editor and its undo stack stay alive.
        tab.n = next;
        tab.draft = draft;
        drop(draft_pins);
        drop(pin);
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
            lang.text(" Раскладки обновлены.", " Workspaces updated.")
        } else {
            ""
        };
        let warning = self.remap_open_paths(&moves, false, cx);
        self.refresh_after_move(&moves, w, cx);
        self.status = format!(
            "{} {path}.{saved} {}{warning}",
            lang.text("Редактор привязан к", "Editor reconnected to"),
            lang.text(
                "Ссылки в заметках не изменены",
                "Links in notes were left unchanged"
            )
        );
        cx.notify();
        Ok(())
    }
}
