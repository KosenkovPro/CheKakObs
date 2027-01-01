use super::*;
mod agent;
mod network;
mod pdf;
mod print_fonts;
pub(crate) use self::pdf::PdfSettings;
pub(crate) use print_fonts::PrintDocument;
use vault::publish::{Edition, FileState, Plan};
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    New,
    Changed,
    Unchanged,
    Removed,
    Selected,
    Linked,
    Blocked,
}
impl Filter {
    fn accepts(self, plan: &Plan, path: &str, checked: Option<bool>) -> bool {
        match self {
            Self::All => true,
            Self::New => checked.is_some() && plan.file_state(path) == FileState::New,
            Self::Changed => checked.is_some() && plan.file_state(path) == FileState::Changed,
            Self::Unchanged => checked.is_some() && plan.file_state(path) == FileState::Unchanged,
            Self::Removed => checked != Some(true) && plan.previously_published(path),
            Self::Selected => checked == Some(true),
            Self::Linked => checked != Some(true),
            Self::Blocked => checked.is_none(),
        }
    }
}
enum EditionSource {
    Upload(vault::launch::PublicationEdit),
    Site(Option<String>),
    Note {
        path: String,
        revision: Option<String>,
    },
}

struct SiteForm {
    title: Entity<InputState>,
    options: vault::publish::Site,
    previous_query: String,
}
pub(super) struct Panel {
    pdf: PdfSettings,
    proof: Option<pdf::Proof>,
    file_title: bool,
    print_css: Option<String>,
    network: Option<network::Form>,
    site: Option<SiteForm>,
    pub(super) note: Option<String>,
    token: Arc<()>,
    pub input: Entity<InputState>,
    _subscription: Subscription,
    pub plan: Option<Arc<Plan>>,
    pub edition: Option<Arc<Edition>>,
    pub(super) visual: Option<web::Preview>,
    text_page: usize,
    review_version: u64,
    pub busy: bool,
    folders: bool,
    exceptions: bool,
    filter: Filter,
    changes: bool,
    pub error: String,
    offset: usize,
}
const TEXT_PAGE: usize = 16384;
type SiteRow<'a> = (&'a str, &'a str, Option<bool>);
type Sources<'a> = std::collections::BTreeMap<&'a str, Vec<&'a str>>;

impl Panel {
    fn visible_rows<'a>(
        &self,
        plan: &'a Plan,
        query: &str,
        lang: vault::UiLanguage,
    ) -> (Vec<SiteRow<'a>>, usize, Sources<'a>) {
        let linked = self.filter == Filter::Linked && !self.folders && !self.exceptions;
        let mut sources = if linked {
            plan.publication_sources()
        } else {
            Sources::new()
        };
        // Surface a matching source first even when many notes share a target.
        if !query.is_empty() {
            for paths in sources.values_mut() {
                if let Some(i) = paths.iter().position(|s| s.to_lowercase().contains(query)) {
                    paths.swap(0, i);
                }
            }
        }
        let p = self;
        let rows = if p.exceptions {
            plan.exceptions()
                .map(|(path, selected, approved)| {
                    (
                        path,
                        if approved {
                            lang.text("Подтверждено", "Approved")
                        } else if selected {
                            lang.text("Проверить", "Review")
                        } else {
                            lang.text("Снято", "Deselected")
                        },
                        Some(selected),
                    )
                })
                .collect()
        } else if p.folders {
            plan.folders_in(lang)
                .map(|(f, status)| (f, status, None))
                .collect()
        } else {
            plan.rows_in(lang)
        };
        let count = rows.iter().filter(|r| r.2 == Some(true)).count();
        let rows: Vec<_> = rows
            .into_iter()
            .filter(|(path, status, checked)| {
                p.exceptions
                    || ((p.folders || p.filter.accepts(plan, path, *checked))
                        && (!linked || sources.contains_key(path))
                        && (query.is_empty()
                            || sources
                                .get(path)
                                .is_some_and(|paths| paths[0].to_lowercase().contains(query))
                            || path.to_lowercase().contains(query)
                            || status.to_lowercase().contains(query)))
            })
            .collect();
        (rows, count, sources)
    }
}
impl Desk {
    fn prompt_publish_file(&mut self, pdf: bool, w: &mut Window, cx: &mut Context<Self>) {
        let ext = if pdf { "pdf" } else { "html" };
        let name = self
            .publish
            .as_ref()
            .and_then(|p| p.note.as_deref())
            .and_then(|p| std::path::Path::new(p).file_stem())
            .map(|n| format!("{}.{ext}", n.to_string_lossy()))
            .unwrap_or_else(|| "index.html".into());
        let Some(p) = self.publish.as_mut() else {
            return;
        };
        let Some(edition) = p.edition.clone() else {
            return;
        };
        if p.busy
            || (pdf
                && (p.note.is_none()
                    || (p.proof.is_none()
                        && !p.visual.as_ref().is_some_and(|view| view.printable()))))
        {
            return;
        }
        if edition.strict_line_breaks() != self.workspace.strict_line_breaks {
            p.error = self
                .appearance
                .language
                .text(
                    "Обновите просмотр после изменения режима переносов",
                    "Refresh after changing line breaks",
                )
                .into();
            cx.notify();
            return;
        }
        let dialog = rfd::AsyncFileDialog::new()
            .add_filter(ext.to_ascii_uppercase(), &[ext])
            .set_file_name(name)
            .save_file();
        let owner = w.window_handle();
        p.busy = true;
        p.error.clear();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let file = dialog.await;
            let _ = owner.update(cx, |_, w, cx| {
                let _ =
                    this.update(cx, |d, cx| {
                        let Some(p) = d.publish.as_mut().filter(|p| {
                            p.edition.as_ref().is_some_and(|e| Arc::ptr_eq(e, &edition))
                        }) else {
                            return;
                        };
                        p.busy = false;
                        if let Some(file) = file {
                            if pdf {
                                if let Some(proof) = &p.proof {
                                    let data = proof.data.clone();
                                    d.save_edition(file.path(), Some(data.as_slice()), w, cx);
                                } else {
                                    d.generate_note_pdf(Some(file.path().to_owned()), w, cx);
                                }
                            } else {
                                d.save_publish(file.path(), w, cx);
                            }
                        }
                        cx.notify();
                    });
            });
        })
        .detach();
    }
    pub(super) fn begin_publish(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled(&Cmd::Publish) || !self.sync(w, cx) {
            return;
        }
        self.start_edition(EditionSource::Site(None), w, cx)
    }
    pub(super) fn begin_note_export(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.enabled(&Cmd::ExportNote) {
            self.export_editor(self.tabs[self.active].e.entity_id(), w, cx);
        }
    }
    pub(crate) fn export_editor(&mut self, id: EntityId, w: &mut Window, cx: &mut Context<Self>) {
        if self.publish.is_some()
            || self.review.is_some()
            || (!self.linked_sources.contains_key(&id) && !self.sync_one_note(id, w, cx))
        {
            return;
        }
        let Some(t) = self.link_source(id).filter(|t| {
            !t.opening
                && !t.e.read(cx).is_composing()
                && t.e.read(cx).value().as_ref() == t.n.text.as_str()
        }) else {
            return;
        };
        self.start_edition(
            EditionSource::Note {
                path: t.n.path.clone(),
                revision: Some(t.n.rev.clone()),
            },
            w,
            cx,
        )
    }

    pub(crate) fn prepare_tree_edition(
        &mut self,
        path: &str,
        site: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if self.publish.is_some()
            || self.review.is_some()
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || !self.tree_note_target(path)
            || (site && !self.enabled(&Cmd::Publish))
        {
            return Err("Finish the current operation and check the selected note");
        }
        if site {
            if !self.sync(w, cx) {
                return Err("Save pending changes before preparing the publication");
            }
            self.start_edition(EditionSource::Site(Some(path.to_owned())), w, cx);
        } else if let Some((id, _)) = self.tree_editor(path) {
            self.export_editor(id, w, cx);
        } else {
            // Read a closed note in the background without replacing the active tab.
            self.start_edition(
                EditionSource::Note {
                    path: path.to_owned(),
                    revision: None,
                },
                w,
                cx,
            );
        }
        if self.publish.is_none() {
            return Err("Cannot prepare the note. Finish editing and refresh desktop_tree");
        }
        Ok(
            serde_json::json!({"state":"pending","path":path,"localExport":!site,"networkStarted":false}),
        )
    }

    pub(crate) fn launch_publication(
        &mut self,
        edit: vault::launch::PublicationEdit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.publish.is_some()
            || self.review.is_some()
            || self.jump_busy(cx)
            || self.mcp_dialog_open()
            || !self.enabled(&Cmd::Publish)
            || !self.sync(w, cx)
        {
            return Err(self.appearance.language.text(
                "Завершите текущую операцию, сохраните заметки и проверьте настройки публикации",
                "Finish the current operation, save your notes and check the publish settings",
            ).into());
        }
        self.start_edition(EditionSource::Upload(edit), w, cx);
        Ok(())
    }

    fn start_edition(&mut self, source: EditionSource, w: &mut Window, cx: &mut Context<Self>) {
        let (note, requested, upload) = match source {
            EditionSource::Note { path, revision } => (Some((path, revision)), None, None),
            EditionSource::Site(path) => (None, path, None),
            EditionSource::Upload(edit) => (None, None, Some(edit)),
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(requested.clone().unwrap_or_default())
                .placeholder(
                    self.appearance
                        .language
                        .text("Поиск по пути или состоянию", "Search by path or status"),
                )
        });
        let subscription = cx.observe(&input, |s, _, cx| {
            if let Some(p) = &mut s.publish {
                p.offset = 0
            }
            cx.notify()
        });
        let token = Arc::new(());
        self.publish = Some(Panel {
            pdf: PdfSettings::default(),
            proof: None,
            file_title: true,
            print_css: None,
            network: None,
            site: None,
            note: note.as_ref().map(|(path, _)| path.clone()),
            input: input.clone(),
            _subscription: subscription,
            token: token.clone(),
            plan: None,
            edition: None,
            visual: None,
            text_page: 0,
            review_version: 0,
            busy: true,
            folders: false,
            exceptions: false,
            filter: Filter::All,
            changes: false,
            error: String::new(),
            offset: 0,
        });
        if let Some((path, revision)) = note {
            let v = self.v.clone();
            let window = w.window_handle();
            let task = cx.background_executor().spawn(async move {
                let plan = match revision {
                    Some(revision) => v.note_export(&path, &revision),
                    None => v.saved_note_export(&path),
                }?;
                let edition = plan.review(&v)?;
                Ok::<_, String>((plan, edition))
            });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = window.update(cx, |_, w, cx| {
                    let _ = this.update(cx, |s, cx| {
                        let Some(p) = s.publish.as_mut().filter(|p| Arc::ptr_eq(&p.token, &token))
                        else {
                            return;
                        };
                        p.busy = false;
                        match result {
                            Ok((plan, edition)) => {
                                p.plan = Some(Arc::new(plan));
                                p.edition = Some(Arc::new(edition));
                                s.toggle_site(w, cx);
                            }
                            Err(e) => p.error = e,
                        }
                        cx.notify();
                    });
                });
            })
            .detach();
            cx.notify();
            return;
        }
        input.update(cx, |q, cx| q.focus(w, cx));
        let v = self.v.clone();
        let task = cx.background_executor().spawn(async move {
            let mut plan = v.publication()?;
            if let Some(edit) = upload {
                plan.stage_publication(edit)?;
            }
            let included = requested
                .as_ref()
                .is_none_or(|path| plan.include_note(path));
            Ok::<_, String>((plan, included))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.publish
                    && Arc::ptr_eq(&p.token, &token)
                {
                    p.busy = false;
                    match result {
                        Ok((plan,included)) => {
                            let review = plan.reviewing_upload();
                            p.plan = Some(Arc::new(plan));
                            if review {
                                s.review_publish(cx);
                                return;
                            }
                            if !included {
                                p.error = s.appearance.language.text(
                                    "Заметка не включена. Проверьте свойство publish, правила папок и доступ к файлу.",
                                    "Note not included. Check the publish property, folder rules and file access.",
                                ).into();
                            }
                        }
                        Err(e) => p.error = e,
                    }
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }
    pub(super) fn close_publish(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .publish
            .as_ref()
            .is_some_and(|p| p.network.is_some() && p.busy)
        {
            return;
        }
        self.publish = None;
        self.focus_document(w, cx);
        cx.notify()
    }
    fn configure_site(&mut self, apply: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.publish.as_mut() else {
            return;
        };
        if p.busy || p.note.is_some() || p.edition.is_some() {
            return;
        }
        let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut) else {
            return;
        };
        p.error.clear();
        p.offset = 0;
        if let Some(form) = &p.site {
            if apply {
                let mut options = form.options.clone();
                options.name = form.title.read(cx).value().to_string();
                if let Err(message) = plan.configure(options) {
                    p.error = message;
                    cx.notify();
                    return;
                }
            }
            let previous = form.previous_query.clone();
            p.site = None;
            p.input.update(cx, |q, cx| {
                q.set_value(previous, w, cx);
                q.focus(w, cx);
            });
        } else {
            let options = plan.site().clone();
            let title = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(self.appearance.language.text("Заметки", "Notes"))
                    .default_value(options.name.clone())
            });
            let previous_query = p.input.read(cx).value().to_string();
            p.input.update(cx, |q, cx| q.set_value("", w, cx));
            title.update(cx, |t, cx| t.focus(w, cx));
            p.site = Some(SiteForm {
                title,
                options,
                previous_query,
            });
        }
        cx.notify();
    }
    pub(super) fn review_publish(&mut self, cx: &mut Context<Self>) {
        self.refresh_edition(None, cx);
    }

    fn set_export_title(&mut self, enabled: bool, w: &Window, cx: &mut Context<Self>) {
        let Some(p) = self.publish.as_mut() else {
            return;
        };
        if p.busy
            || p.note.is_none()
            || p.edition.is_none()
            || p.file_title == enabled
            || p.visual.as_ref().is_some_and(|view| !view.printable())
        {
            return;
        }
        let reopen = p.visual.is_some().then(|| w.window_handle());
        p.file_title = enabled;
        self.refresh_edition(reopen, cx);
    }

    fn refresh_edition(&mut self, reopen: Option<AnyWindowHandle>, cx: &mut Context<Self>) {
        let Some(p) = &mut self.publish else { return };
        if p.busy {
            return;
        }
        if p.site.is_some() {
            return;
        }
        let Some(plan) = p.plan.clone() else { return };
        if let Some(i) = plan
            .exceptions()
            .position(|(_, selected, approved)| selected && !approved)
        {
            p.exceptions = true;
            p.folders = false;
            p.offset = i / 100 * 100;
            p.error.clear();
            cx.notify();
            return;
        }
        p.busy = true;
        p.review_version += 1;
        p.edition = None;
        {
            p.visual = None;
        }
        p.error.clear();
        let token = p.token.clone();
        let v = self.v.clone();
        let file_title = p.file_title;
        let version = p.review_version;
        let task = cx
            .background_executor()
            .spawn(async move { plan.review_with_file_title(&v, file_title) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.publish
                    && Arc::ptr_eq(&p.token, &token)
                    && p.review_version == version
                    && p.busy
                {
                    p.busy = false;
                    match result {
                        Ok(edition) => {
                            p.text_page = 0;
                            p.changes = p.plan.as_ref().is_some_and(|plan| plan.reviewing_upload());
                            p.edition = Some(Arc::new(edition));
                        }
                        Err(e) => p.error = e,
                    }
                    cx.notify()
                }
            });
            if let Some(window) = reopen {
                let _ = window.update(cx, |_, w, cx| {
                    let _ = this.update(cx, |s, cx| {
                        if s.publish.as_ref().is_some_and(|p| {
                            Arc::ptr_eq(&p.token, &token)
                                && p.review_version == version
                                && p.edition.is_some()
                                && p.visual.is_none()
                                && !p.busy
                        }) {
                            s.toggle_site(w, cx);
                        }
                    });
                });
            }
        })
        .detach();
        cx.notify()
    }
    fn generate_note_pdf(
        &mut self,
        file: Option<std::path::PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &mut self.publish else {
            return;
        };
        let (Some(view), Some(edition)) = (&panel.visual, panel.edition.clone()) else {
            return;
        };
        if panel.busy
            || panel.note.is_none()
            || !view.printable()
            || edition.strict_line_breaks() != self.workspace.strict_line_breaks
        {
            return;
        }
        let settings = panel.pdf;
        panel.error.clear();
        let rx = match view.pdf(settings) {
            Ok(rx) => rx,
            Err(error) => {
                panel.error = error;
                cx.notify();
                return;
            }
        };
        panel.busy = true;
        let lang = self.appearance.language;
        let owner = w.window_handle();
        cx.spawn(async move |this, cx| {
            let timeout = rx.downgrade();
            let delay = cx
                .background_executor()
                .timer(std::time::Duration::from_secs(90));
            let _timer = cx.background_executor().spawn(async move {
                delay.await;
                if let Some(rx) = timeout.upgrade() {
                    rx.close();
                }
            });
            let result = rx.recv().await.unwrap_or_else(|_| {
                Err(lang
                    .text(
                        "Не удалось получить PDF. Повторите экспорт",
                        "No PDF was returned. Export again.",
                    )
                    .into())
            });
            let _ = owner.update(cx, |_, w, cx| {
                let _ = this.update(cx, |d, cx| {
                    let Some(p) = d.publish.as_mut().filter(|p| {
                        p.busy
                            && p.note.is_some()
                            && p.edition.as_ref().is_some_and(|e| Arc::ptr_eq(e, &edition))
                    }) else {
                        return;
                    };
                    p.busy = false;
                    match result {
                        Ok(_) if p.pdf != settings => {
                            p.error = lang
                                .text("Параметры PDF изменились", "PDF settings changed")
                                .into();
                        }
                        Ok(data) => match file {
                            Some(file) => d.save_edition(&file, Some(&data), w, cx),
                            None => d.render_pdf_proof(Arc::new(data), 1, cx),
                        },
                        Err(error) => p.error = error,
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    pub(super) fn save_publish(
        &mut self,
        file: &std::path::Path,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_edition(file, None, w, cx);
    }

    fn save_edition(
        &mut self,
        file: &std::path::Path,
        pdf: Option<&[u8]>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &mut self.publish else { return };
        let (Some(plan), Some(edition)) = (&p.plan, &p.edition) else {
            return;
        };
        if edition.strict_line_breaks() != self.workspace.strict_line_breaks {
            p.error = self
                .appearance
                .language
                .text(
                    "Обновите просмотр после изменения режима переносов",
                    "Refresh after changing line breaks",
                )
                .into();
            cx.notify();
            return;
        }
        if let Some(path) = &p.note
            && self.tabs.iter().any(|t| {
                &t.n.path == path
                    && (t.opening
                        || t.e.read(cx).is_composing()
                        || t.e.read(cx).value().as_ref() != t.n.text.as_str())
            })
        {
            p.error = self
                .appearance
                .language
                .text(
                    "В заметке есть несохранённые изменения. Повторите экспорт",
                    "The note has unsaved changes. Export again.",
                )
                .into();
            cx.notify();
            return;
        }
        let (kind, result) = match pdf {
            Some(data) => ("PDF", plan.export_pdf(&self.v, edition, file, data)),
            None => ("HTML", plan.export(&self.v, edition, file)),
        };
        match result {
            Ok(()) => {
                self.status = format!(
                    "{kind} {} · {}",
                    self.appearance.language.text("сохранён", "saved"),
                    file.display()
                );
                self.close_publish(w, cx)
            }
            Err(e) => {
                p.error = e;
                cx.notify()
            }
        }
    }
    pub(super) fn publish_view(&self, p: &Panel, cx: &Context<Self>) -> impl IntoElement {
        if let (Some(form), Some(edition)) = (&p.network, &p.edition) {
            return self.network_view(p, form, edition, cx);
        }
        let lang = self.appearance.language;
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .bg(self.selected())
                .hover(|b| b.bg(self.accent()))
                .child(label)
        };
        let visual = p.visual.is_some() || p.proof.is_some();
        let single = p.note.is_some();
        let mut actions = div().flex().flex_wrap().gap_2().items_center();
        let mut body = div()
            .id((
                if p.edition.is_some() && p.changes {
                    "site-changes"
                } else if p.edition.is_some() {
                    "site-review"
                } else if p.site.is_some() {
                    "site-settings"
                } else if p.exceptions {
                    "site-exceptions"
                } else if p.folders {
                    "site-folders"
                } else {
                    "site-files"
                },
                if p.edition.is_some() {
                    p.text_page
                } else {
                    p.offset + p.filter as usize
                },
            ))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut header = div().flex().flex_col().gap_2().child(
            div()
                .text_sm()
                .text_color(self.muted_text())
                .child(self.appearance.language.text(
                    "Локальный просмотр. Отправка на сервер требует отдельного подтверждения.",
                    "Local preview. Upload requires separate confirmation.",
                )),
        );
        if p.busy {
            body = body.child(if p.edition.is_some() {
                lang.text("Подготовка документа…", "Preparing document…")
            } else {
                lang.text("Проверяем файлы…", "Checking files…")
            })
        } else if let Some(proof) = &p.proof {
            header = div().child(format!(
                "PDF · {} / {} · {} · {} · {}%",
                proof.page,
                proof.count,
                proof.paper_label(),
                proof.sheet_label(lang),
                proof.scale_percent()
            ));
            body = div()
                .id("pdf-proof")
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    img(proof.image.clone())
                        .object_fit(ObjectFit::Contain)
                        .size_full(),
                );
            if proof.page > 1 {
                actions = actions.child(
                    button("proof-prev", lang.text("Назад", "Previous"))
                        .on_click(cx.listener(|s, _, _, cx| s.turn_pdf_proof(false, cx))),
                );
            }
            if proof.page < proof.count {
                actions = actions.child(
                    button("proof-next", lang.text("Далее", "Next"))
                        .on_click(cx.listener(|s, _, _, cx| s.turn_pdf_proof(true, cx))),
                );
            }
            actions = actions
                .child(
                    button("proof-return", lang.text("Параметры PDF", "PDF settings"))
                        .on_click(cx.listener(|s, _, w, cx| s.leave_pdf_proof(w, cx))),
                )
                .child(
                    button("proof-save", lang.text("Сохранить PDF…", "Save PDF…"))
                        .on_click(cx.listener(|s, _, w, cx| s.prompt_publish_file(true, w, cx))),
                );
        } else if let Some(e) = &p.edition {
            header = header
                .child(format!(
                    "{} · {} {} · {} {} · {} {} · {}",
                    if p.changes {
                        lang.text("Изменения", "Changes")
                    } else if visual {
                        lang.text("Локальный HTML", "Local HTML")
                    } else {
                        lang.text("Текстовый просмотр", "Text preview")
                    },
                    lang.text("файлов", "files"), e.files(),
                    e.bytes().div_ceil(1024), lang.text("КиБ", "KiB"),
                    lang.text("скрыто ссылок и HTML", "hidden links and HTML"), e.hidden,
                    if e.strict_line_breaks() { lang.text("Строгие переносы", "Strict line breaks") } else { lang.text("Одиночные переносы", "Single line breaks") }
                ))
                .child(
                    if single {lang.text("Локальная копия без свойств и комментариев. Для PDF откройте предпросмотр. Сохраняйте копию вне хранилища.", "Local copy without properties or comments. Open the preview for PDF. Save outside the vault.")} else {lang.text("Сохранится новый HTML вне хранилища. Старые копии останутся без изменений.", "Save a new HTML file outside the vault. Existing copies will stay unchanged.")},
                );
            if e.note_embeds + e.linked_embeds > 0 {
                header = header.child(format!(
                    "{} {} · {} {}",
                    lang.text(
                        "Встроено заметок и фрагментов",
                        "Embedded notes and fragments"
                    ),
                    e.note_embeds,
                    lang.text("Оставлено ссылками", "Kept as links"),
                    e.linked_embeds
                ));
            }
            if single && p.visual.as_ref().is_none_or(|view| view.printable()) {
                let enabled = p.file_title;
                let label = if enabled {
                    lang.text("Скрыть имя файла в заголовке", "Hide file name as title")
                } else {
                    lang.text(
                        "Добавить имя файла как заголовок",
                        "Include file name as title",
                    )
                };
                let token = p.token.clone();
                let version = p.review_version;
                header = header.child(
                    button("edition-file-title", label)
                        .role(Role::Button)
                        .tab_index(0)
                        .aria_label(label)
                        .focus_visible(|b| b.underline())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.publish.as_ref().is_some_and(|p| {
                                Arc::ptr_eq(&token, &p.token) && p.review_version == version
                            }) {
                                s.set_export_title(!enabled, w, cx);
                            }
                        })),
                );
                let fonts = p.print_css.is_some();
                let label = if fonts {
                    lang.text(
                        "Вернуть стандартные шрифты печати",
                        "Use default print fonts",
                    )
                } else {
                    lang.text("Печатать шрифтами заметки", "Print with note fonts")
                };
                let token = p.token.clone();
                header = header.child(
                    button("edition-print-fonts", label)
                        .role(Role::Button)
                        .tab_index(0)
                        .aria_label(label)
                        .focus_visible(|b| b.underline())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.publish.as_ref().is_some_and(|p| {
                                Arc::ptr_eq(&token, &p.token) && p.review_version == version
                            }) {
                                s.set_print_fonts(!fonts, w, cx);
                            }
                        })),
                );
            }
            if e.tag_count > 0 {
                header = header.child(format!(
                    "{} · {}",
                    lang.text(
                        "Тегов в меню сайта с учётом родительских",
                        "Site tags including parents"
                    ),
                    e.tag_count
                ));
            }
            if e.strict_line_breaks() != self.workspace.strict_line_breaks {
                header = header.child(lang.text(
                    "Режим переносов изменился. Обновите просмотр перед сохранением или печатью.",
                    "Line break settings changed. Refresh the preview before saving or printing.",
                ));
            }
            actions = actions.child(
                button("edition-refresh", lang.text("Обновить", "Refresh"))
                    .on_click(cx.listener(|s, _, _, cx| s.review_publish(cx))),
            );
            if !single {
                header = header.child(e.comparison_label(lang)).child(format!(
                    "{} · {} {} · {} {} · {} {} · {} {}",
                    lang.text("Файлы", "Files"),
                    lang.text("добавится", "added"),
                    e.added,
                    lang.text("изменено", "changed"),
                    e.changed,
                    lang.text("без изменений", "unchanged"),
                    e.files() - e.added - e.changed,
                    lang.text("не войдёт", "removed"),
                    e.removed.len()
                ));
                actions = actions.child(
                    button(
                        "site-changes",
                        if p.changes {
                            lang.text("Текст", "Text")
                        } else {
                            lang.text("Изменения", "Changes")
                        },
                    )
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(p) = &mut s.publish {
                            {
                                p.visual = None;
                            }
                            p.changes = !p.changes;
                            p.text_page = 0;
                        }
                        cx.notify();
                    })),
                );
            }
            if !visual {
                if p.plan.as_ref().is_some_and(|plan| plan.reviewing_upload()) {
                    body = body.child(div().text_sm().child(lang.text(
                        "Сравнение с последней отправкой. Публикация заменит весь сайт. Проверьте все изменения.",
                        "Compared with the last upload. Publishing replaces the entire site. Review all changes.",
                    )));
                }
                let text = if p.changes { &e.changes } else { &e.preview };
                let pages = text.len().div_ceil(TEXT_PAGE).max(1);
                let current = p.text_page.min(pages - 1);
                let start = text.floor_char_boundary(current * TEXT_PAGE);
                let end = text.floor_char_boundary((current + 1) * TEXT_PAGE);
                body = body.child(text[start..end].to_owned());
                if pages > 1 {
                    header = header.child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(button("review-prev", "‹").on_click(cx.listener(
                                |s, _, _, cx| {
                                    if let Some(p) = &mut s.publish {
                                        p.text_page = p.text_page.saturating_sub(1);
                                        cx.notify()
                                    }
                                },
                            )))
                            .child(format!(
                                "{} {} {} {pages}",
                                lang.text("Страница", "Page"),
                                current + 1,
                                lang.text("из", "of")
                            ))
                            .child(button("review-next", "›").on_click(cx.listener(
                                move |s, _, _, cx| {
                                    if let Some(p) = &mut s.publish {
                                        p.text_page = (p.text_page + 1).min(pages - 1);
                                        cx.notify()
                                    }
                                },
                            ))),
                    );
                }
            }
            {
                if let Some(site) = &p.visual {
                    body = div()
                        .id("site-visual")
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .flex_1()
                        .child(site.view());
                    #[cfg(not(windows))]
                    if site.separate() {
                        actions = actions.child(
                            button("edition-focus", lang.text("Показать окно", "Show window"))
                                .on_click(cx.listener(|d, _, _, cx| {
                                    if let Some(p) = &mut d.publish
                                        && let Some(view) = &p.visual
                                    {
                                        p.error = view.focus().err().unwrap_or_default();
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    if site.printable()
                        && e.strict_line_breaks() == self.workspace.strict_line_breaks
                    {
                        if single {
                            header = header.child(self.pdf_controls(p, cx));
                            actions = actions.child(
                                button("edition-proof", lang.text("Просмотр PDF", "Preview PDF"))
                                    .on_click(
                                        cx.listener(|s, _, w, cx| s.generate_note_pdf(None, w, cx)),
                                    ),
                            );
                            actions = actions.child(
                                button("edition-pdf", lang.text("Сохранить PDF…", "Save PDF…"))
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        s.prompt_publish_file(true, w, cx)
                                    })),
                            );
                        }
                        actions = actions.child(
                            button("edition-print", lang.text("Печать / PDF…", "Print / PDF…"))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    if let Some(panel) = &mut s.publish
                                        && let Some(view) = &panel.visual
                                    {
                                        panel.error = view.print().err().unwrap_or_default();
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                }
                actions = actions.child(
                    button(
                        "review-mode",
                        if visual {
                            lang.text("Текст", "Text")
                        } else if single {
                            lang.text("Предпросмотр", "Preview")
                        } else {
                            lang.text("Вид сайта", "Site preview")
                        },
                    )
                    .on_click(cx.listener(|d, _, w, cx| {
                        if let Some(panel) = &mut d.publish {
                            panel.changes = false;
                            panel.text_page = 0;
                        }
                        d.toggle_site(w, cx)
                    })),
                );
            }
            if !single {
                actions = actions.child(button("site-back", lang.text("Назад", "Back")).on_click(
                    cx.listener(|s, _, _, cx| {
                        if let Some(p) = &mut s.publish {
                            {
                                p.visual = None;
                            }
                            p.edition = None;
                            p.error.clear()
                        }
                        cx.notify()
                    }),
                ));
            }
            if e.strict_line_breaks() == self.workspace.strict_line_breaks {
                if !single {
                    actions = actions.child(
                        button(
                            "site-online",
                            self.appearance
                                .language
                                .text("В интернет…", "Publish online…"),
                        )
                        .on_click(cx.listener(|s, _, w, cx| s.open_publication_network(w, cx))),
                    );
                }
                actions = actions.child(
                    button("site-save", lang.text("Сохранить HTML…", "Save HTML…"))
                        .on_click(cx.listener(|s, _, w, cx| s.prompt_publish_file(false, w, cx))),
                );
            }
        } else if single {
            if p.plan.is_some() {
                actions = actions.child(
                    button(
                        "retry-review",
                        lang.text("Повторить просмотр", "Retry preview"),
                    )
                    .on_click(cx.listener(|s, _, _, cx| s.review_publish(cx))),
                );
            }
        } else if let (Some(form), Some(plan)) = (&p.site, &p.plan) {
            let query = p.input.read(cx).value().to_lowercase();
            let paths: Vec<_> = plan
                .selected_notes()
                .filter(|path| query.is_empty() || path.to_lowercase().contains(&query))
                .collect();
            let offset = p.offset.min(paths.len().saturating_sub(1) / 100 * 100);
            header = header
                .child(lang.text("Название сайта", "Site title"))
                .child(Input::new(&form.title))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(
                            button(
                                "site-outline",
                                if form.options.hide_outline {
                                    lang.text("Оглавление · выкл.", "Outline off")
                                } else {
                                    lang.text("Оглавление · вкл.", "Outline on")
                                },
                            )
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(f) = s.publish.as_mut().and_then(|p| p.site.as_mut()) {
                                    f.options.hide_outline = !f.options.hide_outline;
                                    cx.notify();
                                }
                            })),
                        )
                        .child(
                            button(
                                "site-tags",
                                if form.options.hide_tags {
                                    lang.text("Указатель тегов · выкл.", "Tag index off")
                                } else {
                                    lang.text("Указатель тегов · вкл.", "Tag index on")
                                },
                            )
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(f) = s.publish.as_mut().and_then(|p| p.site.as_mut()) {
                                    f.options.hide_tags = !f.options.hide_tags;
                                    cx.notify();
                                }
                            })),
                        )
                        .child(
                            button("site-auto", lang.text("Автоматически", "Automatic")).on_click(
                                cx.listener(|s, _, _, cx| {
                                    if let Some(f) =
                                        s.publish.as_mut().and_then(|p| p.site.as_mut())
                                    {
                                        f.options.home = None;
                                        cx.notify();
                                    }
                                }),
                            ),
                        )
                        .child(
                            button(
                                "site-backlinks",
                                if form.options.hide_backlinks {
                                    lang.text("Обратные ссылки · выкл.", "Backlinks off")
                                } else {
                                    lang.text("Обратные ссылки · вкл.", "Backlinks on")
                                },
                            )
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(f) = s.publish.as_mut().and_then(|p| p.site.as_mut()) {
                                    f.options.hide_backlinks = !f.options.hide_backlinks;
                                    cx.notify();
                                }
                            })),
                        ),
                )
                .child(format!(
                    "{} · {}",
                    lang.text("Стартовая заметка", "Home note"),
                    form.options
                        .home
                        .as_deref()
                        .unwrap_or(lang.text("Первая по пути", "First by path"))
                ))
                .child(div().text_sm().child(lang.text(
                    "Выберите из отмеченных заметок. Настройки сохранятся после экспорта HTML.",
                    "Choose a selected note. Settings will be saved after HTML export.",
                )))
                .child(Input::new(&p.input));
            if paths.is_empty() {
                body = body.child(lang.text(
                    "Подходящих отмеченных заметок нет",
                    "No matching selected notes",
                ));
            }
            for (i, &path) in paths.iter().enumerate().skip(offset).take(100) {
                let chosen = path.to_owned();
                body = body.child(
                    div()
                        .id(("site-home", i))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .when(form.options.home.as_deref() == Some(path), |d| {
                            d.bg(self.selected())
                        })
                        .hover(|d| d.bg(self.selected()))
                        .child(chosen.clone())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(f) = s.publish.as_mut().and_then(|p| p.site.as_mut()) {
                                f.options.home = Some(chosen.clone());
                                cx.notify();
                            }
                        })),
                );
            }
            if paths.len() > 100 {
                actions = actions.child(format!(
                    "{} / {}",
                    offset / 100 + 1,
                    paths.len().div_ceil(100)
                ));
                for (id, label, next) in [
                    ("home-prev", "‹", offset.saturating_sub(100)),
                    ("home-next", "›", offset + 100),
                ] {
                    if next != offset && next < paths.len() {
                        actions = actions.child(button(id, label).on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(p) = &mut s.publish {
                                    p.offset = next;
                                    cx.notify();
                                }
                            },
                        )));
                    }
                }
            }
            actions = actions
                .child(
                    button("site-apply", lang.text("Применить", "Apply"))
                        .on_click(cx.listener(|s, _, w, cx| s.configure_site(true, w, cx))),
                )
                .child(
                    button("site-discard", lang.text("Отмена", "Cancel"))
                        .on_click(cx.listener(|s, _, w, cx| s.configure_site(false, w, cx))),
                );
        } else if let Some(plan) = &p.plan {
            let query = p.input.read(cx).value().to_lowercase();
            let conflicts = plan.exceptions().collect::<Vec<_>>();
            let pending = conflicts
                .iter()
                .filter(|(_, selected, approved)| *selected && !*approved)
                .count();
            let (rows, count, sources) = p.visible_rows(plan, &query, lang);
            let offset = p.offset.min(rows.len().saturating_sub(1) / 100 * 100);
            if p.exceptions {
                header=header.child(lang.text("Заметки с publish: true в исключённых папках", "Notes with publish: true in excluded folders"))
                    .child(format!("{} {count} {} {} · {} {pending}. {}",
                        lang.text("Выбрано", "Selected"), lang.text("из", "of"), conflicts.len(),
                        lang.text("ждут подтверждения", "pending approval"),
                        lang.text("Снимите лишние отметки и подтвердите выбор на этой странице. Изображения из исключённых папок останутся скрыты.",
                            "Deselect unwanted notes and approve this page. Images in excluded folders stay hidden.")));
            } else {
                if !conflicts.is_empty() {
                    header = header.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                button(
                                    "site-exceptions",
                                    lang.text("Проверить исключения", "Review exceptions"),
                                )
                                .on_click(cx.listener(
                                    |s, _, _, cx| {
                                        if let Some(p) = &mut s.publish {
                                            p.exceptions = true;
                                            p.folders = false;
                                            p.offset = 0;
                                            p.error.clear();
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(format!(
                                "publish: true · {} · {} {pending}",
                                conflicts.len(),
                                lang.text("не подтверждено", "pending")
                            )),
                    );
                }
                header=header.child(if p.folders{lang.text("Нажмите на папку, чтобы сменить правило. Заметки с publish: true в исключённых папках требуют подтверждения. publish: false всегда исключается.", "Click a folder to change its rule. Confirm notes marked publish: true in excluded folders. Notes marked publish: false are always excluded.").into()}else{format!("{} · {count}. {}", lang.text("Выбрано файлов", "Selected files"), lang.text("Ссылки на исключённые страницы и внешние сайты скрываются.", "Links to excluded pages and external sites are hidden."))})
                .child(Input::new(&p.input));
            }
            if !p.exceptions && !p.folders {
                let visible_selected = rows
                    .iter()
                    .skip(offset)
                    .take(100)
                    .filter(|row| row.2 == Some(true))
                    .count();
                let hidden = count.saturating_sub(visible_selected);
                if hidden > 0 {
                    header = header.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(format!(
                                "{} · {hidden}",
                                lang.text(
                                    "Выбрано вне этой страницы",
                                    "Selected outside this page"
                                )
                            ))
                            .child(
                                button(
                                    "site-show-selection",
                                    lang.text("Показать выбранные", "Show selection"),
                                )
                                .on_click(cx.listener(
                                    |s, _, w, cx| {
                                        if let Some(p) = s.publish.as_mut()
                                            && !p.busy
                                            && p.edition.is_none()
                                        {
                                            p.filter = Filter::Selected;
                                            p.offset = 0;
                                            p.input.update(cx, |q, cx| q.set_value("", w, cx));
                                            cx.notify();
                                        }
                                    },
                                )),
                            ),
                    );
                }
                let mut tabs = div().flex().flex_wrap().gap_1().text_sm();
                for (id, label, filter) in [
                    ("site-any", lang.text("Все", "All"), Filter::All),
                    ("site-new", lang.text("Новые", "New"), Filter::New),
                    (
                        "site-changed",
                        lang.text("Изменены", "Changed"),
                        Filter::Changed,
                    ),
                    (
                        "site-same",
                        lang.text("Без изменений", "Unchanged"),
                        Filter::Unchanged,
                    ),
                    (
                        "site-removed",
                        lang.text("Не войдут", "Removed"),
                        Filter::Removed,
                    ),
                    (
                        "site-selected",
                        lang.text("Выбраны", "Selected"),
                        Filter::Selected,
                    ),
                    (
                        "site-linked-filter",
                        lang.text("Связанные", "Linked"),
                        Filter::Linked,
                    ),
                    (
                        "site-blocked",
                        lang.text("Недоступны", "Unavailable"),
                        Filter::Blocked,
                    ),
                ] {
                    tabs = tabs.child(
                        button(id, label)
                            .px_2()
                            .when(p.filter == filter, |d| d.bg(self.accent()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.publish {
                                    p.filter = filter;
                                    p.offset = 0;
                                }
                                cx.notify();
                            })),
                    );
                }
                header = header.child(tabs);
                if p.filter == Filter::Linked {
                    header = header.child(div().text_sm().child(
                        lang.text("Здесь показаны прямые ссылки из выбранных заметок на файлы вне издания. Ищите по имени файла или источника. После выбора появятся ссылки добавленных заметок.", "These files are linked from selected notes but are outside the edition. Search by file or source. Selecting a note reveals its links.")
                    ));
                }
                let mut batch = div().flex().gap_2().items_center().text_sm().child(format!(
                    "{} {}",
                    lang.text("Найдено", "Matches"),
                    rows.len()
                ));
                for (id, label, value) in [
                    (
                        "site-check",
                        lang.text("Выбрать на странице", "Select page"),
                        true,
                    ),
                    (
                        "site-uncheck",
                        lang.text("Снять на странице", "Deselect page"),
                        false,
                    ),
                ] {
                    let paths: Vec<_> = rows
                        .iter()
                        .skip(offset)
                        .take(100)
                        .filter(|r| r.2 == Some(!value))
                        .map(|r| r.0.to_owned())
                        .collect();
                    if paths.is_empty() {
                        continue;
                    }
                    batch =
                        batch.child(button(id, label).on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = &mut s.publish
                                && !p.busy
                                && let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut)
                            {
                                for path in &paths {
                                    plan.toggle(path);
                                }
                                cx.notify();
                            }
                        })));
                }
                header = header.child(batch);
            }
            for (i, &(path, status, checked)) in rows.iter().enumerate().skip(offset).take(100) {
                let name = path.to_owned();
                let enabled = p.folders || checked.is_some();
                let mark = match checked {
                    Some(true) => "☑",
                    Some(false) => "☐",
                    None if p.folders => "▸",
                    None => "–",
                };
                body = body.child(
                    div()
                        .id(("site-entry", i))
                        .flex()
                        .items_center()
                        .gap_2()
                        .py_1()
                        .px_2()
                        .rounded_md()
                        .child(div().text_color(self.accent()).child(mark))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(name.clone())
                                .when_some(sources.get(path), |d, paths| {
                                    let mut label =
                                        format!("{} {}", lang.text("Из", "From"), paths[0]);
                                    if paths.len() > 1 {
                                        label.push_str(&format!(
                                            " {} {}",
                                            lang.text("и ещё", "and others"),
                                            paths.len() - 1
                                        ));
                                    }
                                    d.child(div().text_xs().child(label))
                                })
                                .when(p.exceptions, |d| {
                                    d.child(div().text_xs().child(format!(
                                        "{} · {}",
                                        lang.text("Исключена папка", "Excluded folder"),
                                        plan.exception_folder(path).unwrap_or_default()
                                    )))
                                }),
                        )
                        .child(div().text_sm().child(status.to_owned()))
                        .when(enabled, |d| {
                            d.cursor_pointer()
                                .hover(|b| b.bg(self.selected()))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(p) = &mut s.publish
                                        && !p.busy
                                        && let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut)
                                    {
                                        if p.folders {
                                            plan.cycle(&name)
                                        } else {
                                            plan.toggle(&name)
                                        }
                                        cx.notify()
                                    }
                                }))
                        }),
                )
            }
            if rows.is_empty() {
                body = body.child(lang.text("Нет совпадений", "No matches"))
            }
            if rows.len() > 100 {
                header = header.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(button("site-prev", "‹").on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(p) = &mut s.publish {
                                    p.offset = offset.saturating_sub(100)
                                }
                                cx.notify()
                            },
                        )))
                        .child(format!(
                            "{}–{} {} {}",
                            offset + 1,
                            (offset + 100).min(rows.len()),
                            lang.text("из", "of"),
                            rows.len()
                        ))
                        .child(button("site-next", "›").on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(p) = &mut s.publish {
                                    p.offset = offset + 100
                                }
                                cx.notify()
                            },
                        ))),
                )
            }
            if p.exceptions {
                let paths: Vec<_> = conflicts
                    .iter()
                    .skip(offset)
                    .take(100)
                    .filter(|(_, selected, approved)| *selected && !*approved)
                    .map(|(path, _, _)| path.to_string())
                    .collect();
                actions = actions.child(
                    button("site-all", lang.text("Все файлы", "All files")).on_click(cx.listener(
                        |s, _, _, cx| {
                            if let Some(p) = &mut s.publish {
                                p.exceptions = false;
                                p.offset = 0;
                            }
                            cx.notify();
                        },
                    )),
                );
                if count > 0 {
                    actions = actions.child(
                        button(
                            "site-exceptions-none",
                            lang.text("Снять все отметки", "Deselect all"),
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(p) = &mut s.publish
                                && !p.busy
                                && let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut)
                            {
                                plan.dismiss_exceptions();
                                p.error.clear();
                                cx.notify();
                            }
                        })),
                    );
                }
                if !paths.is_empty() {
                    actions = actions.child(
                        button(
                            "site-confirm",
                            lang.text("Подтвердить на странице", "Approve page"),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = &mut s.publish
                                && !p.busy
                                && let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut)
                            {
                                for path in &paths {
                                    plan.approve_exception(path);
                                }
                                if let Some(i) = plan
                                    .exceptions()
                                    .position(|(_, selected, approved)| selected && !approved)
                                {
                                    p.offset = i / 100 * 100;
                                }
                                cx.notify();
                            }
                        })),
                    );
                }
            } else {
                actions = actions
                    .child(
                        button("site-configure", lang.text("Сайт", "Site"))
                            .on_click(cx.listener(|s, _, w, cx| s.configure_site(false, w, cx))),
                    )
                    .child(
                        button(
                            "site-folder",
                            if p.folders {
                                lang.text("Файлы", "Files")
                            } else {
                                lang.text("Папки", "Folders")
                            },
                        )
                        .on_click(cx.listener(|s, _, w, cx| {
                            if let Some(p) = &mut s.publish {
                                p.folders = !p.folders;
                                p.offset = 0;
                                p.input.update(cx, |q, cx| q.set_value("", w, cx))
                            }
                            cx.notify()
                        })),
                    )
                    .child(
                        button(
                            "site-linked",
                            lang.text("Добавить все связанные", "Add all linked notes"),
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(p) = &mut s.publish
                                && let Some(plan) = p.plan.as_mut().and_then(Arc::get_mut)
                            {
                                plan.linked();
                                cx.notify()
                            }
                        })),
                    );
            }
            actions = actions.child(
                button(
                    "site-preview",
                    if pending > 0 {
                        lang.text("К проверке", "Review")
                    } else {
                        lang.text("Предпросмотр", "Preview")
                    },
                )
                .on_click(cx.listener(|s, _, _, cx| s.review_publish(cx))),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(
                div()
                    .w_full()
                    .h_full()
                    .max_w(px(if visual { 1320. } else { 760. }))
                    .max_h(px(if visual { 980. } else { 680. }))
                    .bg(self.panel())
                    .rounded_lg()
                    .shadow_lg()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div().text_xl().child(
                            p.note
                                .as_ref()
                                .map(|path| format!("{} · {path}", lang.text("Экспорт", "Export")))
                                .unwrap_or_else(|| {
                                    lang.text(
                                        "Публикация · Просмотр сайта",
                                        "Publish · Site preview",
                                    )
                                    .into()
                                }),
                        ),
                    )
                    .child(header)
                    .child(body)
                    .when(!p.error.is_empty(), |d| d.child(p.error.clone()))
                    .child(
                        actions.flex_wrap().child(
                            button("site-dismiss", lang.text("Закрыть", "Close"))
                                .on_click(cx.listener(|s, _, w, cx| s.close_publish(w, cx))),
                        ),
                    ),
            )
    }
}
