use super::*;
mod create;
pub(super) use create::NewVault;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct Initial {
    request: Option<vault::launch::Request>,
    guard: Option<launch::relay::Startup>,
    event_done: Option<async_channel::Sender<()>>,
}

#[derive(Default)]
struct LoadProgress {
    paths: AtomicUsize,
    reading_settings: AtomicBool,
}

impl LoadProgress {
    fn snapshot(&self) -> (usize, bool) {
        (
            self.paths.load(Ordering::Relaxed),
            self.reading_settings.load(Ordering::Relaxed),
        )
    }
}

pub(super) struct Opening {
    request_id: usize,
    cancelled: Arc<AtomicBool>,
    initial: Option<Initial>,
    visited: Arc<LoadProgress>,
    created: bool,
    name: String,
}

impl Drop for Opening {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

enum Source {
    Picked(PathBuf),
    System(PathBuf, Vec<String>),
    Recent(PathBuf),
    Selected(vault::VaultFolder),
}

impl Source {
    fn path(&self) -> &std::path::Path {
        match self {
            Self::Picked(path) | Self::Recent(path) | Self::System(path, _) => path,
            Self::Selected(folder) => folder.path(),
        }
    }
}

struct PreparedVault {
    vault: Vault,
    workspace: vault::Result<vault::Workspace>,
    layouts: vault::Result<vault::Layouts>,
    folder: vault::VaultFolder,
    reservation: Option<launch::relay::Startup>,
}

fn prepare_vault(
    source: Source,
    current: Arc<Vault>,
    cancel: &AtomicBool,
    visited: &LoadProgress,
    documents: &[String],
    route: bool,
) -> Result<Option<PreparedVault>, String> {
    let cancelled = || cancel.load(Ordering::Acquire);
    if cancelled() {
        return Ok(None);
    }
    let mut system = None;
    let folder = match source {
        Source::System(path, args) => {
            let folder = vault::VaultFolder::select(&path)?;
            let req = launch::system_event_request(&args)?;
            req.check_selected_folder(&folder)?;
            system = Some((req, args));
            folder
        }
        Source::Picked(path) => vault::VaultFolder::select(&path)?,
        Source::Recent(path) => {
            let selected = vault::VaultFolder::select(&path)?;
            if selected.path() != path {
                return Err("Папка недоступна или путь изменился. Выберите папку заново".into());
            }
            selected
        }
        Source::Selected(folder) => folder,
    };
    if current.is_current_vault(folder.path()) {
        return Ok(None);
    }
    drop(current);
    folder.check()?;
    let reservation = if route {
        let result = if let Some((req, args)) = system {
            launch::relay::switch_request(folder.path(), &req, &args, cancelled)?
        } else {
            launch::relay::switch(folder.path(), cancelled)?
        };
        match result {
            launch::relay::Switch::Focused => return Ok(None),
            launch::relay::Switch::Local(guard) => guard,
        }
    } else {
        None
    };
    let vault =
        folder.open_with_progress(cancelled, |n| visited.paths.store(n, Ordering::Relaxed))?;
    if cancelled() {
        return Ok(None);
    }
    for file in documents {
        if cancelled() {
            return Ok(None);
        }
        vault.resolve_desktop_launch(file, true, true)?;
    }
    visited.reading_settings.store(true, Ordering::Relaxed);
    let workspace = vault.workspace();
    if cancelled() {
        return Ok(None);
    }
    let layouts = vault.layouts();
    Ok(Some(PreparedVault {
        vault,
        workspace,
        layouts,
        folder,
        reservation,
    }))
}

#[derive(Clone, Copy)]
pub(crate) struct Profile {
    pub visible: bool,
    pub actions: bool,
    size: f32,
    weight: f32,
    text: Rgba,
    hover: Rgba,
}

impl Profile {
    pub(crate) fn resolve(d: &Desk) -> Self {
        Self::from_appearance(&d.appearance)
    }

    pub(crate) fn from_appearance(a: &vault::Appearance) -> Self {
        let theme = &a.theme_colors;
        let style = theme.tasks(a.light);
        let (visible, actions) = style.profile_visibility();
        let (size, weight) = style.profile_font();
        let text = theme
            .get(a.light, "--vault-profile-color")
            .map(rgba)
            .or_else(|| theme.get(a.light, "--text-normal").map(rgba))
            .unwrap_or_else(|| rgb(if a.light { 0x272433 } else { 0xeeeaf9 }));
        let hover = theme
            .get(a.light, "--vault-profile-color-hover")
            .map(rgba)
            .unwrap_or(text);
        Self {
            visible,
            actions,
            size,
            weight,
            text,
            hover,
        }
    }

    pub(crate) fn name_button(self, button: Stateful<Div>, background: Rgba) -> Stateful<Div> {
        button
            .text_size(px(self.size))
            .line_height(px((self.size * 1.4).ceil()))
            .font_weight(FontWeight(self.weight))
            .text_color(self.text)
            .hover(move |d| d.bg(background).text_color(self.hover))
    }

    pub(crate) fn sample(self, a: &vault::Appearance, lang: vault::UiLanguage) -> Div {
        let color = |key, light, dark| {
            a.theme_colors
                .get(a.light, key)
                .map(rgba)
                .unwrap_or_else(|| rgb(if a.light { light } else { dark }))
        };
        let panel = div().flex().items_center().p_1().rounded_md().bg(color(
            "--background-secondary",
            0xf6f6f6,
            0x262626,
        ));
        if !self.visible {
            return panel
                .text_xs()
                .text_color(color("--text-muted", 0x606060, 0xb3b3b3))
                .child(lang.text("Профиль хранилища скрыт", "Vault profile hidden"));
        }
        let name = div()
            .id(("vault-profile-sample", usize::from(a.light)))
            .min_w_0()
            .flex_1()
            .truncate()
            .rounded_md()
            .px_3()
            .py_2()
            .child(lang.text("Моё хранилище", "My vault"));
        panel
            .child(self.name_button(
                name,
                color("--background-modifier-hover", 0xeaeaea, 0x303030),
            ))
            .child(Desk::colored_glyph(Icon::ChevronDown, 14., self.text))
            .when(self.actions, |row| {
                row.child(
                    div()
                        .px_2()
                        .child(Desk::colored_glyph(Icon::Settings, 17., self.text)),
                )
            })
    }

    pub(crate) fn describe(self, open: bool) -> serde_json::Value {
        serde_json::json!({
            "visible":open && self.visible,
            "actionsVisible":open && self.actions,
            "enabledByTheme":self.visible,
            "actionsEnabledByTheme":self.actions,
            "fontSizePx":self.size,
            "fontWeight":self.weight,
            "color":tree_style::hex(self.text),
            "colorHover":tree_style::hex(self.hover)
        })
    }
}

fn display_path(path: &std::path::Path) -> String {
    let path = path.to_string_lossy();
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
}

impl Desk {
    pub(super) fn switch_vault(
        &mut self,
        recent: Option<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.appearance.language;
        if let Some(path) = &recent {
            if self.v.is_current_vault(path) {
                return;
            }
            match self.v.recent_vaults() {
                Ok(paths) if paths.contains(path) => (),
                Ok(_) => {
                    self.status = lang
                        .text(
                            "Список хранилищ изменился. Откройте меню заново",
                            "Vault list changed. Reopen the menu",
                        )
                        .into();
                    return;
                }
                Err(e) => {
                    self.status = e;
                    return;
                }
            }
        }
        if self.mcp_dialog_open() || self.jump_busy(cx) || !self.guard_window_fields(cx) {
            return;
        }
        let from_menu = recent.is_some();
        let Some(path) = recent.or_else(|| {
            rfd::FileDialog::new()
                .set_title(lang.text("Открыть папку как хранилище", "Open folder as vault"))
                .pick_folder()
        }) else {
            return;
        };
        self.begin_vault_open(
            if from_menu {
                Source::Recent(path)
            } else {
                Source::Picked(path)
            },
            w,
            cx,
        );
    }

    pub(super) fn begin_startup(
        &mut self,
        folder: vault::VaultFolder,
        guard: launch::relay::Startup,
        request: Option<vault::launch::Request>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load_vault(
            Source::Selected(folder),
            Some(Initial {
                request,
                guard: Some(guard),
                event_done: None,
            }),
            w,
            cx,
        );
    }

    pub(super) fn begin_system_launch(
        &mut self,
        path: PathBuf,
        request: vault::launch::Request,
        args: Vec<String>,
        done: async_channel::Sender<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.load_vault(
            Source::System(path, args),
            Some(Initial {
                request: Some(request),
                guard: None,
                event_done: Some(done),
            }),
            w,
            cx,
        );
    }

    fn begin_vault_open(&mut self, source: Source, w: &mut Window, cx: &mut Context<Self>) {
        self.load_vault(source, None, w, cx)
    }

    fn load_vault(
        &mut self,
        source: Source,
        initial: Option<Initial>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.appearance.language;
        let from_menu = matches!(source, Source::Recent(_));
        let created = initial.is_none() && matches!(source, Source::Selected(_));
        let documents = initial
            .as_ref()
            .and_then(|i| i.request.as_ref())
            .map(|r| r.explorer_documents().to_vec())
            .unwrap_or_default();
        let explicit_document = !documents.is_empty();
        let visited = Arc::new(LoadProgress::default());
        let route = self.route_vaults && initial.as_ref().is_none_or(|i| i.guard.is_none());
        let cancelled = Arc::new(AtomicBool::new(false));
        static NEXT_REQUEST: AtomicUsize = AtomicUsize::new(0);
        self.opening_vault = Some(Opening {
            request_id: NEXT_REQUEST.fetch_add(1, Ordering::Relaxed),
            cancelled: cancelled.clone(),
            initial,
            visited: visited.clone(),
            created,
            name: source
                .path()
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        });
        self.view_focus.focus(w, cx);
        cx.notify();
        let current = self.v.clone();
        let session = self.vault_session.clone();
        let stop = cancelled.clone();
        let progress = visited.clone();
        let finished = cancelled.clone();
        cx.spawn(async move |this, cx| {
            let mut last = (0, false);
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                if finished.load(Ordering::Acquire) {
                    break;
                }
                let count = progress.snapshot();
                if count != last && this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
                last = count;
            }
        })
        .detach();
        let task = cx.background_executor().spawn(async move {
            prepare_vault(source, current, &stop, &visited, &documents, route)
        });
        let main = w.window_handle();
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            let _ = main.update(cx, |_, w, cx| {
                let _ = this.update(cx, |s, cx| {
                    if !Arc::ptr_eq(&s.vault_session, &session)
                        || !s
                            .opening_vault
                            .as_ref()
                            .is_some_and(|p| Arc::ptr_eq(&p.cancelled, &cancelled))
                    {
                        return;
                    }
                    let mut initial = s
                        .opening_vault
                        .take()
                        .and_then(|mut opening| opening.initial.take());
                    cx.notify();
                    let prepared = match result {
                        Err(e) => {
                            s.status = launch::relay::message(e, lang);
                            s.focus_document(w, cx);
                            return;
                        }
                        Ok(None) => {
                            s.status = lang
                                .text("Хранилище уже открыто", "Vault already open")
                                .into();
                            s.focus_document(w, cx);
                            return;
                        }
                        Ok(Some(v)) => v,
                    };
                    if from_menu
                        && !s
                            .v
                            .recent_vaults()
                            .is_ok_and(|paths| paths.iter().any(|p| p == prepared.folder.path()))
                    {
                        s.status = lang
                            .text(
                                "Список хранилищ изменился. Откройте меню заново",
                                "Vault list changed. Reopen the menu",
                            )
                            .into();
                        s.focus_document(w, cx);
                        return;
                    }
                    if s.mcp_dialog_open() || s.jump_busy(cx) || cx.has_active_drag() {
                        s.status = lang
                            .text(
                                "Завершите действие и выберите папку заново",
                                "Finish the current operation and choose the folder again",
                            )
                            .into();
                        return;
                    }
                    // Other windows and background saves can change while the new tree loads.
                    if !s.guard_main_close(w, cx) {
                        return;
                    }
                    let Some(parked) = s.save_session_pinned(w, cx) else {
                        return;
                    };
                    if prepared.folder.check().is_err() {
                        s.status = lang
                            .text(
                                "Путь изменился во время открытия",
                                "The path changed while opening the vault",
                            )
                            .into();
                        s.focus_document(w, cx);
                        return;
                    }
                    if s.verify_parked_notes(&parked, cx).is_err() {
                        s.focus_document(w, cx);
                        return;
                    }
                    s.enter_prepared_vault(
                        prepared.vault,
                        prepared.workspace,
                        prepared.layouts,
                        explicit_document,
                        w,
                        cx,
                    );
                    drop(parked);
                    // Do not release the outgoing vault until the replacement
                    // has passed every check and is installed in this window.
                    let reservation = initial
                        .as_mut()
                        .and_then(|i| i.guard.take())
                        .or(prepared.reservation);
                    let gate = reservation.map(|r| {
                        s.vault_lease = Some(r.lease);
                        r.gate
                    });
                    let remembered = if initial.is_none() {
                        s.v.remember_vault()
                    } else {
                        Ok(())
                    };
                    if let Some(initial) = initial {
                        if initial.request.is_some() {
                            s.daily_pending = false;
                        }
                        let target = cx.weak_entity();
                        let current = s.vault_session.clone();
                        w.on_next_frame(move |w, cx| {
                            let _event_done = initial.event_done;
                            let _guard = gate;
                            if let Some(req) = initial.request {
                                let _ = target.update(cx, |s, cx| {
                                    if Arc::ptr_eq(&current, &s.vault_session)
                                        && s.opening_vault.is_none()
                                    {
                                        s.launch(Ok(req), w, cx);
                                    }
                                });
                            }
                        });
                    }
                    if let Err(e) = remembered {
                        s.status = format!(
                            "{} · {e}",
                            lang.text(
                                "Хранилище открыто. Не удалось обновить список",
                                "Vault opened. Could not update recent vaults"
                            )
                        );
                    }
                });
            });
        })
        .detach();
    }

    pub(super) fn cancel_vault_open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(opening) = self.opening_vault.take() {
            if let Some(done) = opening.initial.as_ref().and_then(|i| i.event_done.as_ref()) {
                let _ = done.try_send(());
            }
            let lang = self.appearance.language;
            self.status = if opening.created {
                lang.text(
                    "Открытие отменено. Новая папка сохранена",
                    "Opening cancelled. The new folder was kept",
                )
            } else {
                lang.text("Открытие отменено", "Opening cancelled")
            }
            .into();
            self.focus_document(w, cx);
            cx.notify();
        }
    }

    pub(super) fn opening_vault_view(&self, opening: &Opening, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let progress = match opening.visited.snapshot() {
            (_, true) => lang
                .text(
                    "Читаем настройки и раскладку…",
                    "Reading settings and layout…",
                )
                .to_string(),
            (0, _) => lang
                .text("Проверяем папку…", "Checking folder…")
                .to_string(),
            (n, _) => format!("{} · {n}", lang.text("Просмотрено путей", "Paths scanned")),
        };
        div()
            .absolute()
            .inset_0()
            .occlude()
            .when(self.v.name().is_some(), |d| d.bg(rgba(0x00000066)))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .bg(self.panel())
                    .rounded_lg()
                    .shadow_lg()
                    .p_4()
                    .w(px(360.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(Self::colored_glyph(Icon::Folder, 18., self.accent()))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(lang.text("Открываем хранилище…", "Opening vault…")),
                    )
                    .child(div().truncate().child(opening.name.clone()))
                    .child(
                        div()
                            .id("vault-loading-progress")
                            .role(Role::ProgressIndicator)
                            .aria_label(format!("{} · {progress}", opening.name))
                            .text_sm()
                            .text_color(self.muted_text())
                            .child(progress),
                    )
                    .child(
                        Button::new("cancel-vault-open")
                            .label(lang.text("Отмена  ·  Esc", "Cancel  ·  Esc"))
                            .on_click(cx.listener(|s, _, w, cx| s.cancel_vault_open(w, cx))),
                    ),
            )
    }

    fn forget_vault(&mut self, shown: &[PathBuf], path: &std::path::Path, cx: &mut Context<Self>) {
        if self.opening_vault.is_some() {
            return;
        }
        let lang = self.appearance.language;
        self.status = match self.v.forget_recent_vault(shown, path) {
            Ok(()) => lang
                .text(
                    "Папка убрана из недавних. Файлы сохранены",
                    "Removed from recent vaults. Files kept",
                )
                .into(),
            Err(e) => e,
        };
        if self.v.name().is_none() {
            self.start_vaults = self.v.recent_vaults().unwrap_or_default();
        }
        cx.notify();
    }

    pub(super) fn start_vault_list(&self, mut list: Div, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let hover = self.selected();
        list = list.child(
            Button::new("start-create-vault")
                .ghost()
                .label(lang.text("Создать хранилище…", "Create vault…"))
                .on_click(cx.listener(|s, _, w, cx| s.show_new_vault(w, cx))),
        );
        if self.start_vaults.is_empty() {
            return list;
        }
        list = list.child(
            div()
                .text_sm()
                .mt_4()
                .mb_1()
                .text_color(self.accent())
                .child(lang.text("Недавние хранилища", "Recent vaults")),
        );
        let shown = Arc::new(self.start_vaults.clone());
        for (i, path) in self.start_vaults.iter().enumerate() {
            let shown = shown.clone();
            let open = path.clone();
            let forget = path.clone();
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let label = display_path(path);
            let tooltip = label.clone();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id(("open-recent-vault", i))
                            .role(Role::Button)
                            .tab_index(0)
                            .aria_label(label.clone())
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .gap_3()
                            .items_center()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover))
                            .focus_visible(move |d| d.bg(hover))
                            .tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(w, cx)
                            })
                            .child(self.glyph(Icon::Folder, 17.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(div().truncate().child(name))
                                    .child(div().truncate().text_xs().opacity(0.7).child(label)),
                            )
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if s.v.name().is_none() {
                                    s.action(Cmd::RecentVault(open.clone()), w, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new(("forget-recent-vault", i))
                            .ghost()
                            .accessibility_label(format!(
                                "{} · {}",
                                lang.text("Убрать из недавних", "Remove from recent vaults"),
                                display_path(path)
                            ))
                            .tooltip(lang.text("Убрать из недавних", "Remove from recent vaults"))
                            .child(self.glyph(Icon::Close, 14.))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if s.v.name().is_none() {
                                    s.forget_vault(&shown, &forget, cx);
                                }
                            })),
                    ),
            );
        }
        list
    }

    fn folder_in_new_window(&mut self, cx: &mut Context<Self>) {
        if !self.route_vaults || self.mcp_dialog_open() {
            return;
        }
        let lang = self.appearance.language;
        let Some(folder) = rfd::FileDialog::new()
            .set_title(lang.text("Открыть папку в новом окне", "Open folder in new window"))
            .pick_folder()
        else {
            return;
        };
        if folder
            .canonicalize()
            .is_ok_and(|p| self.v.is_current_vault(&p))
        {
            self.status = lang
                .text(
                    "Хранилище уже открыто в этом окне",
                    "Vault already open in this window",
                )
                .into();
        } else {
            let result = std::env::current_exe().and_then(|exe| {
                std::process::Command::new(exe)
                    .arg("--vault")
                    .arg(folder)
                    .spawn()
            });
            self.status = match result {
                Ok(_) => lang
                    .text("Открываем окно хранилища…", "Opening vault window…")
                    .into(),
                Err(e) => e.to_string(),
            };
        }
        cx.notify();
    }

    pub(super) fn vault_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let desk = cx.weak_entity();
        let lang = self.appearance.language;
        Button::new("vault-switcher")
            .ghost()
            .w(px(26.))
            .label("⌄")
            .accessibility_label(lang.text("Переключить хранилище", "Switch vault"))
            .tooltip(lang.text("Недавние хранилища", "Recent vaults"))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, w, cx| {
                let Some(owner) = desk.upgrade() else {
                    return menu;
                };
                let s = owner.read(cx);
                let vault = Arc::downgrade(&s.v);
                let action = |title: String, cmd: Cmd| {
                    let desk = desk.clone();
                    let vault = vault.clone();
                    PopupMenuItem::new(title).on_click(move |_, w, cx| {
                        let _ = desk.update(cx, |s, cx| {
                            if vault.ptr_eq(&Arc::downgrade(&s.v)) {
                                s.action(cmd.clone(), w, cx)
                            }
                        });
                    })
                };
                let mut menu = menu.item(action(
                    lang.text("Открыть папку как хранилище…", "Open folder as vault…")
                        .into(),
                    Cmd::Folder,
                ));
                let create_owner = desk.clone();
                let create_session = s.vault_session.clone();
                menu = menu.item(
                    PopupMenuItem::new(lang.text("Создать хранилище…", "Create vault…")).on_click(
                        move |_, w, cx| {
                            let _ = create_owner.update(cx, |s, cx| {
                                if Arc::ptr_eq(&create_session, &s.vault_session) {
                                    s.show_new_vault(w, cx);
                                }
                            });
                        },
                    ),
                );
                if s.route_vaults && s.v.name().is_some() {
                    let owner = desk.clone();
                    let session = s.vault_session.clone();
                    menu = menu.item(
                        PopupMenuItem::new(
                            lang.text("Открыть папку в новом окне…", "Open folder in new window…"),
                        )
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                if Arc::ptr_eq(&session, &s.vault_session) {
                                    s.folder_in_new_window(cx);
                                }
                            });
                        }),
                    );
                }
                let paths = match s.v.recent_vaults() {
                    Ok(paths) => paths,
                    Err(e) => return menu.label(e),
                };
                if paths.is_empty() {
                    return menu.label(lang.text("Нет недавних хранилищ", "No recent vaults"));
                }
                menu = menu
                    .item(PopupMenuItem::separator())
                    .label(lang.text("Недавние хранилища", "Recent vaults"));
                for path in &paths {
                    let display = path.to_string_lossy();
                    let label = display.strip_prefix(r"\\?\").unwrap_or(&display);
                    let active = s.v.is_current_vault(path);
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let title = if label.chars().count() > 56 {
                        let tail = label
                            .chars()
                            .rev()
                            .take(35)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<String>();
                        format!("{name} · …{tail}")
                    } else {
                        label.to_string()
                    };
                    menu = menu.item(
                        action(title, Cmd::RecentVault(path.clone()))
                            .accessibility_label(label.to_string())
                            .checked(active)
                            .disabled(active),
                    );
                }
                let owner = desk.clone();
                let session = s.vault_session.clone();
                let shown = Arc::new(paths.clone());
                menu = menu.item(PopupMenuItem::separator()).submenu(
                    lang.text("Убрать из недавних", "Remove from recent vaults"),
                    w,
                    cx,
                    move |mut sub, _, _| {
                        for path in shown.iter() {
                            let owner = owner.clone();
                            let session = session.clone();
                            let shown = shown.clone();
                            let path = path.clone();
                            sub = sub.item(PopupMenuItem::new(display_path(&path)).on_click(
                                move |_, _, cx| {
                                    let _ = owner.update(cx, |s, cx| {
                                        if Arc::ptr_eq(&session, &s.vault_session) {
                                            s.forget_vault(&shown, &path, cx);
                                        }
                                    });
                                },
                            ));
                        }
                        sub
                    },
                );
                let desk = desk.clone();
                menu.item(
                    PopupMenuItem::new(
                        lang.text("Очистить список недавних", "Clear recent vaults"),
                    )
                    .on_click(move |_, _, cx| {
                        let _ = desk.update(cx, |s, cx| {
                            if !vault.ptr_eq(&Arc::downgrade(&s.v)) {
                                return;
                            }
                            s.status = match s.v.clear_recent_vaults(&paths) {
                                Ok(()) => lang
                                    .text(
                                        "Список недавних хранилищ очищен",
                                        "Recent vaults cleared",
                                    )
                                    .into(),
                                Err(e) => e,
                            };
                            if s.v.name().is_none() {
                                s.start_vaults = s.v.recent_vaults().unwrap_or_default();
                            }
                            cx.notify();
                        });
                    }),
                )
            })
    }
}
