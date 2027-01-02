//! Version browser with explicitly confirmed remote restores. No database connection survives a load.
use super::*;
use crate::sync_archive::SyncHistory;
use std::path::Path;
use vault::pair::webdav::ArchiveKey;

mod mcp;
mod remote;

const PAGE: usize = 40;
const CHUNK: usize = 12_000;

#[derive(Default)]
struct Snapshot {
    deleted: Option<crate::sync_archive::DeletedPage>,
    restore: Option<remote::Restore>,
    versions: Vec<(i64, u64)>,
    selected: Option<usize>,
    locked: bool,
    read_error: Option<String>,
    text: String,
    offsets: Vec<usize>,
    diff: Option<(usize, usize)>,
}

impl Snapshot {
    fn load(
        archive: &str,
        path: &str,
        key: Option<Arc<ArchiveKey>>,
        target: Option<i64>,
        compare: bool,
    ) -> vault::Result<Self> {
        let locked = key.is_none();
        let db = match key {
            None => SyncHistory::open(Path::new(archive), path, None)?,
            Some(key) => SyncHistory::open_with_key(Path::new(archive), path, Some(key))?,
        };
        let versions = db.versions()?;
        Self::from_versions(
            versions.clone(),
            locked && db.encrypted(),
            target,
            compare,
            move |index| db.read(versions[index].0),
        )
    }

    fn from_versions(
        versions: Vec<(i64, u64)>,
        locked: bool,
        target: Option<i64>,
        compare: bool,
        read: impl Fn(usize) -> vault::Result<String>,
    ) -> vault::Result<Self> {
        let selected = match target {
            Some(id) => Some(
                versions
                    .iter()
                    .position(|v| v.0 == id)
                    .ok_or("Версия больше недоступна")?,
            ),
            None => (!versions.is_empty()).then_some(0),
        };
        let mut state = Self {
            versions,
            selected,
            locked,
            ..Self::default()
        };
        if let Some(i) = selected
            && !state.locked
        {
            let raw = match read(i) {
                Ok(text) => text,
                Err(error) => {
                    state.read_error = Some(error);
                    return Ok(state);
                }
            };
            if compare {
                state.versions.get(i + 1).ok_or("Нет предыдущей версии")?;
                let prior = read(i + 1)?;
                drop(read);
                if [&raw, &prior]
                    .iter()
                    .any(|text| text.lines().take(100_001).count() > 100_000)
                {
                    return Err("Для сравнения поддерживается до 100 000 строк на версию".into());
                }
                let changes = vault::comparison::compare(&prior, &raw);
                state.diff = Some((changes.added, changes.removed));
                for line in changes.lines {
                    state.text.push_str(match (line.left, line.right) {
                        (None, None) => "  ",
                        (None, Some(_)) => "+ ",
                        (_, None) => "− ",
                        _ => "  ",
                    });
                    state.text.push_str(line.text.trim_end_matches('\r'));
                    state.text.push('\n');
                }
            } else {
                state.text = raw;
            }
            state.offsets = state
                .text
                .char_indices()
                .step_by(CHUNK)
                .map(|(i, _)| i)
                .collect();
            state.offsets.push(state.text.len());
        }
        Ok(state)
    }
}

pub(super) struct Browser {
    handle: AnyWindowHandle,
    session: std::sync::Weak<()>,
    generation: u64,
    share_text: bool,
    closing: bool,
    owner: WeakEntity<Desk>,
    root: String,
    path: String,
    snapshot: Snapshot,
    key: Option<Arc<ArchiveKey>>,
    remote: Option<Arc<remote::Session>>,
    password: Entity<InputState>,
    secret: Entity<InputState>,
    error: Option<String>,
    loading: bool,
    review: Option<vault::pair::SyncState>,
    restored: Option<i64>,
    deleted_before: i64,
    from_deleted: bool,
    page: usize,
    chunk: usize,
    scroll: ScrollHandle,
}

impl Browser {
    fn restore(&mut self, generation: u64, confirm: bool, cx: &mut Context<Self>) {
        let (Some(parent), Some(session)) = (self.owner.upgrade(), self.session.upgrade()) else {
            return;
        };
        let desk = parent.read(cx);
        if !Arc::ptr_eq(&session, &desk.vault_session) || !desk.workspace.pairing {
            return;
        }
        let vault = desk.v.clone();
        self.restore_for_vault(generation, confirm, vault, cx);
    }

    // Both callers verify that the archive still belongs to the current desk.
    fn restore_for_vault(
        &mut self,
        generation: u64,
        confirm: bool,
        vault: Arc<Vault>,
        cx: &mut Context<Self>,
    ) {
        if self.loading || self.closing || self.generation != generation || self.error.is_some() {
            return;
        }
        let (Some(remote), Some(plan)) = (self.remote.clone(), self.snapshot.restore.clone())
        else {
            return;
        };
        let Some(state) = vault.sync_state().ok().filter(|v| !v.paused) else {
            self.review = None;
            self.error = Some("Проверьте состояние синхронизации и обновите список".into());
            cx.notify();
            return;
        };
        if !confirm {
            self.review = Some(state);
            self.generation = self.generation.wrapping_add(1);
            cx.notify();
            return;
        }
        if self.review != Some(state) {
            self.review = None;
            cx.notify();
            return;
        }
        self.review = None;
        self.restored = None;
        self.share_text = false;
        self.loading = true;
        self.generation = self.generation.wrapping_add(1);
        let job = cx.background_executor().spawn(async move {
            if vault.sync_state()? != state {
                return Err("Состояние синхронизации изменилось. Обновите список".into());
            }
            remote.restore(&plan)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                s.loading = false;
                s.snapshot.restore = None;
                match result {
                    Ok(id) => {
                        s.restored = Some(id);
                        s.load(None, false, cx);
                    }
                    Err(e) => s.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn needs_login(&self) -> bool {
        self.root.starts_with("https://") && self.remote.is_none()
    }

    fn lock_archive(&mut self, cx: &mut Context<Self>) {
        self.review = None;
        self.restored = None;
        self.share_text = false;
        self.key = None;
        self.remote = None;
        if self.needs_login() {
            self.snapshot = Snapshot::default();
            self.page = 0;
            self.chunk = 0;
        }
        self.snapshot.locked = true;
        self.snapshot.text = String::new();
        self.snapshot.offsets.clear();
        self.snapshot.diff = None;
        self.snapshot.read_error = None;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
        cx.notify();
    }

    fn secret_input(w: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        cx.new(|cx| {
            InputState::new(w, cx)
                .masked(true)
                .validate(|s, _| s.len() <= 512 && !s.chars().any(char::is_control))
        })
    }

    fn browse_deleted(
        &mut self,
        operation: &str,
        version: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.loading
            || self.closing
            || self.review.is_some()
            || !self.secret.read(cx).value().is_empty()
            || self.secret.read(cx).is_composing()
        {
            return false;
        }
        let Some(session) = &self.remote else {
            return false;
        };
        let mut path = String::new();
        let mut before = self.deleted_before;
        let mut target = None;
        let mut deletion = None;
        match operation {
            "deletedFirst" if self.path.is_empty() => before = i64::MAX,
            "deletedNext" if self.path.is_empty() => {
                let Some(last) = self
                    .snapshot
                    .deleted
                    .as_ref()
                    .filter(|page| page.more)
                    .and_then(|page| page.entries.last())
                else {
                    return false;
                };
                before = last.deletion;
            }
            "deletedOpen" if self.path.is_empty() => {
                let Some(item) = self.snapshot.deleted.as_ref().and_then(|page| {
                    page.entries
                        .iter()
                        .find(|row| Some(row.deletion.to_string().as_str()) == version)
                }) else {
                    return false;
                };
                path = item.path.clone();
                target = Some(item.version);
                deletion = Some(item.deletion);
            }
            "deletedBack" if self.from_deleted => {}
            _ => return false,
        }
        let Ok(next) = session.at(&path) else {
            return false;
        };
        self.deleted_before = before;
        self.from_deleted = deletion.is_some();
        self.remote = Some(Arc::new(next));
        self.path = path;
        self.snapshot = Snapshot::default();
        self.restored = None;
        self.key = None;
        self.share_text = false;
        self.page = 0;
        self.chunk = 0;
        self.load_checked(target, false, deletion, cx);
        true
    }

    fn load(&mut self, target: Option<i64>, compare: bool, cx: &mut Context<Self>) {
        self.load_checked(target, compare, None, cx)
    }

    fn load_checked(
        &mut self,
        target: Option<i64>,
        compare: bool,
        deletion: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        if self.loading || self.needs_login() {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.review = None;
        self.loading = true;
        self.error = None;
        let (root, path, key) = (self.root.clone(), self.path.clone(), self.key.clone());
        let remote = self.remote.clone();
        let before = self.deleted_before;
        let job = cx.background_executor().spawn(async move {
            if let Some(session) = remote {
                if path.is_empty() {
                    session.deleted(before)
                } else {
                    session.load(&path, key, target, deletion, compare)
                }
            } else {
                Snapshot::load(&root, &path, key, target, compare)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                s.loading = false;
                match result {
                    Ok(snapshot) => {
                        if snapshot.locked {
                            s.share_text = false;
                        }
                        s.page = snapshot.selected.unwrap_or_default() / PAGE;
                        s.chunk = 0;
                        s.scroll = ScrollHandle::new();
                        s.snapshot = snapshot;
                    }
                    Err(error) => {
                        if s.remote.is_some() && s.snapshot.versions.is_empty() && !s.from_deleted {
                            s.lock_archive(cx);
                        }
                        if s.snapshot.locked {
                            s.key = None;
                        }
                        s.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Browser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div();
        };
        let d = owner.read(cx);
        let lang = d.appearance.language;
        let (bg, fg, hover, active, muted, line) = (
            d.panel(),
            d.normal_text(),
            d.chrome_hover(),
            d.panel_active(),
            d.muted_text(),
            d.chrome_line(),
        );
        let button = move |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .cursor_pointer()
                .rounded_md()
                .text_sm()
                .px_2()
                .py_1()
                .bg(active)
                .hover(move |el| el.bg(hover))
                .child(label)
        };
        let state = &self.snapshot;
        let header = div()
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(line)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(
                        if self.path.is_empty() {
                            lang.text("Удалённые заметки", "Deleted notes").to_owned()
                        } else {
                            self.path.clone()
                        },
                    ))
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(muted)
                            .child(self.root.clone()),
                    ),
            )
            .when(
                self.from_deleted
                    && !self.loading
                    && self.review.is_none()
                    && self.remote.is_some(),
                |bar| {
                    bar.child(
                        button("deleted-back", lang.text("К удалённым", "Back to deleted"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.browse_deleted("deletedBack", None, cx);
                            })),
                    )
                },
            )
            .when(!state.locked && state.selected.is_some(), |bar| {
                let label = if self.share_text {
                    lang.text("Отключить текст для MCP", "Stop sharing text with MCP")
                } else {
                    lang.text("Разрешить MCP читать текст", "Share text with MCP")
                };
                bar.child(
                    button("share-archive-text", label)
                        .when(self.share_text, |b| b.text_color(d.accent()))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if s.share_text || (!s.snapshot.locked && !s.loading) {
                                s.share_text = !s.share_text;
                                s.generation = s.generation.wrapping_add(1);
                                cx.notify();
                            }
                        })),
                )
            })
            .child(
                button("refresh", lang.text("Обновить", "Refresh"))
                    .on_click(cx.listener(|s, _, _, cx| s.load(None, false, cx))),
            )
            .child(
                button("close", lang.text("Закрыть", "Close"))
                    .on_click(|_, w, _| w.remove_window()),
            );
        let mut list = div().id("versions").overflow_y_scroll().min_h_0().flex_1();
        for (i, &(id, time)) in state
            .versions
            .iter()
            .enumerate()
            .skip(self.page * PAGE)
            .take(PAGE)
        {
            let selected = state.selected == Some(i);
            list = list.child(
                div()
                    .id(("version", i))
                    .role(Role::Button)
                    .p_2()
                    .rounded_md()
                    .when(selected, |d| d.bg(active))
                    .cursor_pointer()
                    .hover(move |el| el.bg(hover))
                    .child(format!("#{id}"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(vault::pair::local_version_time(time)),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| s.load(Some(id), false, cx))),
            );
        }
        let pages = state.versions.len().div_ceil(PAGE);
        let nav = div()
            .flex()
            .items_center()
            .gap_1()
            .when(self.page > 0, |d| {
                d.child(button("newer", "←").on_click(cx.listener(|s, _, _, cx| {
                    s.page = s.page.saturating_sub(1);
                    cx.notify()
                })))
            })
            .child(format!("{}/{}", self.page + 1, pages))
            .when(self.page + 1 < pages, |d| {
                d.child(
                    button("older", "→").on_click(cx.listener(move |s, _, _, cx| {
                        if s.page + 1 < s.snapshot.versions.len().div_ceil(PAGE) {
                            s.page += 1;
                            cx.notify()
                        }
                    })),
                )
            });
        let side = div()
            .flex()
            .flex_col()
            .w(px(200.))
            .h_full()
            .p_2()
            .gap_2()
            .border_r_1()
            .border_color(line)
            .child(format!(
                "{} · {}",
                lang.text("Версии", "Versions"),
                state.versions.len()
            ))
            .child(list)
            .when(pages > 1, |d| d.child(nav));
        let mut pane = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3();
        if (self.key.is_some() || self.remote.is_some()) && !self.loading {
            pane = pane.child(
                button("lock", lang.text("Заблокировать архив", "Lock archive")).on_click(
                    cx.listener(|s, _, w, cx| {
                        if s.loading {
                            return;
                        }
                        s.secret = Browser::secret_input(w, cx);
                        s.lock_archive(cx);
                    }),
                ),
            );
        }
        if let Some(version) = self.restored {
            pane = pane.child(format!(
                "{} #{version}",
                lang.text("На сервере создана версия", "Created server version")
            ));
        }
        if let Some(e) = &self.error {
            pane = pane.child(div().text_sm().child(e.clone()));
        }
        if self.loading {
            pane = pane.child(lang.text("Загрузка…", "Loading…"));
        } else if self.needs_login() {
            pane = pane
                .child(lang.text(
                    "Подключиться к истории CheKak Sync",
                    "Connect to CheKak Sync history",
                ))
                .child(div().text_sm().child(self.root.clone()))
                .child(lang.text("Пароль сервера для ckobs", "Server password for ckobs"))
                .child(Input::new(&self.password))
                .child(
                    button("login", lang.text("Подключиться", "Connect")).on_click(cx.listener(
                        |s, _, w, cx| {
                            if !s.needs_login() || s.loading || s.password.read(cx).is_composing() {
                                return;
                            }
                            let login = remote::Session::new(
                                &s.root,
                                &s.path,
                                s.password.read(cx).value().as_str(),
                            );
                            s.password = Browser::secret_input(w, cx);
                            match login {
                                Ok(session) => {
                                    s.remote = Some(Arc::new(session));
                                    s.load(None, false, cx);
                                }
                                Err(e) => {
                                    s.error = Some(e);
                                    cx.notify();
                                }
                            }
                        },
                    )),
                );
        } else if let Some(page) = &state.deleted {
            let generation = self.generation;
            let mut nav = div().flex().gap_2();
            if self.deleted_before != i64::MAX {
                nav = nav.child(
                    button("deleted-first", lang.text("К новым", "Newest")).on_click(cx.listener(
                        move |s, _, _, cx| {
                            if s.generation == generation {
                                s.browse_deleted("deletedFirst", None, cx);
                            }
                        },
                    )),
                );
            }
            if page.more {
                nav = nav.child(
                    button("deleted-next", lang.text("Более ранние", "Older")).on_click(
                        cx.listener(move |s, _, _, cx| {
                            if s.generation == generation {
                                s.browse_deleted("deletedNext", None, cx);
                            }
                        }),
                    ),
                );
            }
            let mut rows = div()
                .id("deleted-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.scroll);
            if page.entries.is_empty() {
                rows = rows.child(lang.text("Нет удалённых заметок", "No deleted notes"));
            }
            for (index, row) in page.entries.iter().enumerate() {
                let id = row.deletion.to_string();
                rows = rows.child(
                    div()
                        .id(("deleted", index))
                        .role(Role::Button)
                        .cursor_pointer()
                        .p_2()
                        .hover(move |el| el.bg(hover))
                        .child(row.path.clone())
                        .child(div().text_sm().text_color(muted).child(format!(
                            "{} · #{}",
                            vault::pair::local_version_time(row.time),
                            row.version
                        )))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if s.generation == generation {
                                s.browse_deleted("deletedOpen", Some(&id), cx);
                            }
                        })),
                );
            }
            pane = pane.child(nav).child(rows);
        } else if let Some(i) = state.selected {
            let id = state.versions[i].0;
            if state.locked {
                pane = pane
                    .child(lang.text(
                        "Для чтения введите ключ CheKak Sync",
                        "Enter your CheKak Sync key to read this version",
                    ))
                    .child(Input::new(&self.secret))
                    .child(
                        button("unlock", lang.text("Открыть", "Unlock")).on_click(cx.listener(
                            move |s, _, w, cx| {
                                if s.loading || s.secret.read(cx).is_composing() {
                                    return;
                                }
                                let key =
                                    ArchiveKey::from_reader(s.secret.read(cx).value().as_bytes());
                                s.secret = Browser::secret_input(w, cx);
                                match key {
                                    Ok(key) => {
                                        s.key = Some(Arc::new(key));
                                        s.load(Some(id), false, cx);
                                    }
                                    Err(e) => {
                                        s.error = Some(e);
                                        cx.notify();
                                    }
                                }
                            },
                        )),
                    );
            } else if let Some(error) = &state.read_error {
                pane = pane.child(format!("#{id} · {error}"));
            } else {
                let mut tools = div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(format!("#{id}"));
                if let Some((added, removed)) = state.diff {
                    tools = tools.child(format!("+{added}  −{removed}")).child(
                        button("source", lang.text("Текст", "Text"))
                            .on_click(cx.listener(move |s, _, _, cx| s.load(Some(id), false, cx))),
                    );
                } else if i + 1 < state.versions.len() {
                    tools = tools.child(
                        button(
                            "diff",
                            lang.text("Сравнить с предыдущей", "Compare with previous"),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| s.load(Some(id), true, cx))),
                    );
                }
                if let Some(plan) = &state.restore
                    && self.error.is_none()
                {
                    let generation = self.generation;
                    if self.review.is_some() {
                        let action = if plan.deleted {
                            lang.text("Восстановить удалённую заметку", "Restore deleted note")
                        } else {
                            lang.text("Заменить текущую версию", "Replace current version")
                        };
                        pane=pane.child(div().text_sm().child(format!(
                            "{action} #{} → #{} · {} · {}. {}",plan.current,plan.source,self.path,self.root,
                            lang.text("Будет создана новая версия на сервере. Локальная заметка останется без изменений.",
                            "A new server version will be created. The local note will stay unchanged."))));
                        tools = tools
                            .child(
                                button("cancel-restore", lang.text("Отмена", "Cancel")).on_click(
                                    cx.listener(move |s, _, _, cx| {
                                        if s.generation == generation {
                                            s.review = None;
                                            s.generation = s.generation.wrapping_add(1);
                                            cx.notify();
                                        }
                                    }),
                                ),
                            )
                            .child(
                                button(
                                    "confirm-restore",
                                    lang.text("Подтвердить на сервере", "Confirm on server"),
                                )
                                .on_click(
                                    cx.listener(move |s, _, _, cx| s.restore(generation, true, cx)),
                                ),
                            );
                    } else {
                        tools = tools.child(
                            button(
                                "review-restore",
                                lang.text("Восстановить на сервере…", "Restore on server…"),
                            )
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.restore(generation, false, cx)),
                            ),
                        );
                    }
                }
                let chunks = state.offsets.len().saturating_sub(1);
                if chunks > 1 {
                    tools = tools
                        .when(self.chunk > 0, |d| {
                            d.child(button("prev", "←").on_click(cx.listener(|s, _, _, cx| {
                                s.chunk = s.chunk.saturating_sub(1);
                                s.scroll = ScrollHandle::new();
                                cx.notify()
                            })))
                        })
                        .child(format!("{}/{}", self.chunk + 1, chunks))
                        .when(self.chunk + 1 < chunks, |d| {
                            d.child(button("next", "→").on_click(cx.listener(|s, _, _, cx| {
                                if s.chunk + 2 < s.snapshot.offsets.len() {
                                    s.chunk += 1;
                                    s.scroll = ScrollHandle::new();
                                    cx.notify()
                                }
                            })))
                        });
                }
                let text = if chunks == 0 {
                    if state.diff.is_some() {
                        lang.text("Версии совпадают", "Versions are identical")
                            .to_owned()
                    } else {
                        lang.text("Пустая версия", "Empty version").to_owned()
                    }
                } else {
                    state.text[state.offsets[self.chunk]..state.offsets[self.chunk + 1]].to_owned()
                };
                pane = pane.child(tools).child(
                    div()
                        .id("text")
                        .flex_1()
                        .min_h_0()
                        .overflow_scroll()
                        .track_scroll(&self.scroll)
                        .map(crate::fonts::code_style)
                        .child(text),
                );
            }
        } else if self.error.is_none() {
            pane = pane.child(lang.text("Версий пока нет", "No versions yet"));
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .map(crate::fonts::ui_style)
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .when(!self.path.is_empty(), |el| el.child(side))
                    .child(pane),
            )
    }
}

impl Desk {
    pub(super) fn launch_sync_history(
        &mut self,
        root: String,
        path: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.workspace.pairing {
            return Err("Включите синхронизацию в настройках".into());
        }
        let (display_id, bounds) = crate::placement::restore(
            None,
            crate::placement::parent_display(w, cx),
            [880., 580.],
            cx,
        )
        .ok_or("Нет доступного экрана")?;
        let area = bounds.get_bounds().size;
        let lang = self.appearance.language;
        let options = WindowOptions {
            app_id: Some(crate::APP_ID.into()),
            window_bounds: Some(bounds),
            display_id,
            window_min_size: Some(size(area.width.min(px(480.)), area.height.min(px(260.)))),
            titlebar: Some(TitlebarOptions {
                title: Some(
                    lang.text("История CheKak Sync", "CheKak Sync history")
                        .into(),
                ),
                ..Default::default()
            }),
            ..Default::default()
        };
        let session = self.vault_session.clone();
        let registration = Arc::downgrade(&session);
        let owner = cx.weak_entity();
        let focus = self.cli_focus.clone();
        let opening = std::rc::Rc::downgrade(&self.window_openings);
        let pending = cx.open_window(options, move |win, cx| {
            let handle = win.window_handle();
            let panel = cx.new(|cx| {
                focus.track(win, cx);
                let mut valid = false;
                if let Some(parent) = owner.upgrade() {
                    valid = Arc::ptr_eq(&session, &parent.read(cx).vault_session)
                        && parent.read(cx).workspace.pairing;
                    cx.observe(&parent, move |_: &mut Browser, parent, cx| {
                        let d = parent.read(cx);
                        if !Arc::ptr_eq(&session, &d.vault_session) || !d.workspace.pairing {
                            cx.defer(move |cx| {
                                let _ = handle.update(cx, |_, w, _| w.remove_window());
                            });
                        }
                    })
                    .detach();
                    cx.observe_release(&parent, move |_, _, cx| {
                        cx.defer(move |cx| {
                            let _ = handle.update(cx, |_, w, _| w.remove_window());
                        });
                    })
                    .detach();
                }
                let secret = Browser::secret_input(win, cx);
                let mut browser = Browser {
                    handle,
                    session: registration,
                    generation: 0,
                    share_text: false,
                    closing: false,
                    owner,
                    root,
                    path,
                    password: Browser::secret_input(win, cx),
                    secret,
                    key: None,
                    remote: None,
                    loading: false,
                    review: None,
                    restored: None,
                    deleted_before: i64::MAX,
                    from_deleted: false,
                    error: None,
                    page: 0,
                    chunk: 0,
                    scroll: ScrollHandle::new(),
                    snapshot: Snapshot::default(),
                };
                if valid {
                    let entry = cx.weak_entity();
                    let parent = browser.owner.clone();
                    cx.defer(move |cx| {
                        let _ = parent.update(cx, |desk, _| {
                            desk.sync_archives.retain(|v| v.upgrade().is_some());
                            desk.sync_archives.push(entry);
                        });
                    });
                    browser.load(None, false, cx);
                } else {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, w, _| w.remove_window());
                    });
                }
                browser
            });
            cx.new(|cx| Root::new(panel, win, cx))
        });
        cx.spawn(async move |desk, cx| {
            let _opening = opening;
            if pending.await.is_err() {
                let _ = desk.update(cx, |d, cx| {
                    d.status = lang
                        .text(
                            "Не удалось открыть историю CheKak Sync",
                            "Unable to open CheKak Sync history",
                        )
                        .into();
                    cx.notify();
                });
            }
        })
        .detach();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{CHUNK, Snapshot};
    use crate::sync_archive::{APP, database, digest};

    #[test]
    fn versions_preserve_utf8_and_bad_head_does_not_hide_older_text() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("archive");
        let db = database(&root, true, "sync.sqlite3", APP,
            "PRAGMA application_id=0x434b5331; PRAGMA user_version=1;
             CREATE TABLE versions(id INTEGER PRIMARY KEY,path TEXT,kind TEXT,digest TEXT,size INTEGER,created INTEGER);
             CREATE TABLE objects(hash TEXT PRIMARY KEY,body BLOB);", false).unwrap();
        let text = format!("{}\n", "Я".repeat(CHUNK + 1));
        for (i, body) in [text.as_str(), "changed\n", "broken\n"]
            .into_iter()
            .enumerate()
        {
            let hash = if i == 2 {
                digest(b"wrong")
            } else {
                digest(body.as_bytes())
            };
            db.execute(
                "INSERT INTO objects VALUES(?1,?2)",
                rusqlite::params![hash, body.as_bytes()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO versions VALUES(?1,'A.md','file',?2,?3,1)",
                rusqlite::params![i + 1, hash, body.len()],
            )
            .unwrap();
        }
        drop(db);
        let root = root.to_str().unwrap();
        let load = |id, diff| Snapshot::load(root, "A.md", None, id, diff).unwrap();
        let head = load(None, false);
        assert!(head.read_error.is_some());
        assert_eq!(head.versions.len(), 3);
        let prior = load(Some(1), false);
        assert_eq!(prior.offsets, [0, CHUNK * 2, text.len()]);
        assert_eq!(prior.text, text);
        assert_eq!(load(Some(2), true).diff, Some((1, 1)));
    }
}
