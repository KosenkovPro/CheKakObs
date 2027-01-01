use super::*;
mod callback;
mod capture;
mod command;
mod explorer;
mod tab;
pub(crate) use explorer::{Queue as ExplorerQueue, wait_for_scan};
pub(super) mod relay;
pub(super) use capture::UriReview;
use std::path::PathBuf;
use vault::launch::{Action, Pane, Request, is_uri};

pub(super) fn start() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1).peekable();
    let first = args.peek().and_then(|s| s.to_str()).unwrap_or_default();
    let folder = if matches!(first, "--open-file" | "--open-item") {
        let item = first == "--open-item";
        args.next();
        if item && args.peek().is_none() {
            run_with(None, None);
            return Ok(());
        }
        let raw = args
            .next()
            .and_then(|v| v.into_string().ok())
            .ok_or("Укажите документ CheKakObs")?;
        if args.peek().is_some() {
            let mut batch = vec!["--open-item".to_owned(), raw];
            for arg in args {
                if batch.len() > DOCUMENT_LIMIT {
                    return Err(format!("Выберите до {DOCUMENT_LIMIT} документов"));
                }
                batch.push(
                    arg.into_string()
                        .map_err(|_| "Некорректный путь документа")?,
                );
            }
            let request = document_selection(&batch)?;
            return start_request(None, Some(request), &batch);
        }
        let request = if item && system_uri(&raw) {
            Request::uri(&raw)?
        } else if file_uri(&raw) {
            Request::document_uri(&raw)?
        } else {
            Request::document(&raw)?
        };
        return start_request(None, Some(request), &[raw]);
    } else if first == "--open-uri" {
        args.next();
        // Desktop launchers can omit %u when started from the app menu.
        if args.peek().is_none() {
            run_with(None, None);
            return Ok(());
        }
        let raw = args
            .next()
            .and_then(|s| s.into_string().ok())
            .ok_or("Некорректная ссылка")?;
        if args.next().is_some() || !system_uri(&raw) {
            return Err("Ожидается одна ссылка chekakobs://".into());
        }
        return start_request(None, Some(Request::uri(&raw)?), &[raw]);
    } else if first == "--vault" {
        args.next();
        Some(PathBuf::from(
            args.next()
                .filter(|s| !s.is_empty())
                .ok_or("Укажите папку после --vault")?,
        ))
    } else if file_uri(first)
        || absolute_document(first)
        || is_uri(first)
        || first.starts_with("vault=")
        || matches!(
            first,
            "open"
                | "search"
                | "daily"
                | "unique"
                | "choose-vault"
                | "command"
                | "web"
                | "bookmark"
                | "history:open"
                | "template:insert"
                | "sync:open"
                | "publish:add"
                | "publish:remove"
                | "tab:open"
                | "workspace:save"
                | "workspace:delete"
        )
    {
        None
    } else {
        if first.starts_with('-') || first.contains("://") {
            return Err("Неизвестный параметр запуска".into());
        }
        args.next().map(PathBuf::from)
    };
    let args = args
        .map(|s| s.into_string().map_err(|_| "Некорректный аргумент"))
        .collect::<Result<Vec<_>, _>>()?;
    let request = parse_request(&args)?;
    start_request(folder, request, &args)
}

// Enforce the same transport budget before routing, even with no other
// process running. JSON escaping can increase the size of local paths.
fn document_selection(args: &[String]) -> Result<Request, String> {
    relay::encode(args).map_err(|_| "Слишком большая подборка. Выберите меньше документов")?;
    Request::documents(&args[1..])
}

fn parse_request(args: &[String]) -> Result<Option<Request>, String> {
    Ok(match args {
        [] => None,
        [flag, items @ ..] if flag == "--open-item" && items.len() > 1 => {
            Some(document_selection(args)?)
        }
        [raw] if file_uri(raw) => Some(Request::document_uri(raw)?),
        [raw] if absolute_document(raw) => Some(Request::document(raw)?),
        [raw] if is_uri(raw) => Some(Request::uri(raw)?),
        _ => Some(Request::cli(args)?),
    })
}

fn start_request(
    folder: Option<PathBuf>,
    request: Option<Request>,
    args: &[String],
) -> Result<(), String> {
    if request
        .as_ref()
        .is_some_and(|r| matches!(r.action, Action::ChooseVault))
    {
        if folder.is_some() {
            return Err("Для выбора хранилища не указывайте --vault".into());
        }
        run_with(None, None);
        return Ok(());
    }
    if folder.is_none()
        && request.as_ref().is_some_and(|r| {
            matches!(
                r.action,
                Action::Command(_)
                    | Action::Web { .. }
                    | Action::Workspace(_)
                    | Action::Tab(_)
                    | Action::Bookmark(_)
                    | Action::History(_)
                    | Action::TemplatePreview { .. }
                    | Action::SyncHistory { .. }
                    | Action::Publication(_)
            )
        })
    {
        return Err("Для команды укажите хранилище через --vault".into());
    }
    if folder.is_none()
        && let Some(req) = &request
        && relay::forward(req, None, args)?
    {
        return Ok(());
    }
    let folder = if request.is_some() {
        let Some(path) = folder.or_else(|| {
            rfd::FileDialog::new()
                .set_title("Выберите хранилище для команды CheKakObs")
                .pick_folder()
        }) else {
            return Ok(());
        };
        Some(path)
    } else {
        folder
    };
    if let Some(path) = &folder {
        let focus = Request {
            vault: None,
            action: Action::Vault,
        };
        let open = ["open".to_owned()];
        let req = request.as_ref().unwrap_or(&focus);
        let selected = vault::VaultFolder::select(path)?;
        req.check_selected_folder(&selected)?;
        let startup = relay::acquire(req, selected.path())?;
        selected.check()?;
        if !relay::forward(
            req,
            Some(selected.path()),
            if request.is_some() { args } else { &open },
        )? {
            let reservation = startup.map(relay::Pending::reserve).transpose()?;
            selected.check()?;
            let initial = reservation.map(|guard| (selected, guard));
            run_session(folder, request, None, initial);
        }
        return Ok(());
    }
    run_with(folder, request);
    Ok(())
}

fn absolute_document(raw: &str) -> bool {
    std::path::Path::new(raw).is_absolute() && vault::launch::is_document_path(raw)
}

fn file_uri(raw: &str) -> bool {
    raw.split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("file"))
}

fn external_request(raw: &str) -> Result<Request, String> {
    if file_uri(raw) {
        Request::document_uri(raw)
    } else {
        Request::uri(raw)
    }
}

fn system_uri(raw: &str) -> bool {
    raw.split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("chekakobs"))
}

pub(super) struct SystemLinks {
    events: async_channel::Receiver<Vec<String>>,
    skipped: Arc<std::sync::atomic::AtomicUsize>,
}

impl SystemLinks {
    pub(super) fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

use vault::launch::DOCUMENT_LIMIT;

// One slot per Finder event, with a bounded URL count and byte budget.
fn system_batch(urls: impl IntoIterator<Item = String>) -> (Vec<String>, usize) {
    let mut batch = Vec::new();
    let mut bytes = 0;
    let mut skipped = 0;
    for raw in urls {
        if (!system_uri(&raw) && !file_uri(&raw))
            || raw.len() > 32768
            || batch.len() >= DOCUMENT_LIMIT
            || bytes + raw.len() > relay::LIMIT
        {
            skipped += 1;
            continue;
        }
        bytes += raw.len();
        batch.push(raw);
    }
    if skipped > 0 {
        return (Vec::new(), skipped + batch.len());
    }
    (batch, 0)
}

fn system_arguments(mut batch: Vec<String>) -> Vec<String> {
    if batch.len() > 1 {
        batch.insert(0, "--open-item".to_owned());
    }
    batch
}

pub(super) fn system_event_request(args: &[String]) -> Result<Request, String> {
    match args {
        [raw] if file_uri(raw) || system_uri(raw) => external_request(raw),
        [flag, items @ ..]
            if flag == "--open-item"
                && items.len() > 1
                && items.iter().all(|item| file_uri(item)) =>
        {
            document_selection(args)
        }
        _ => Err("Выберите документы отдельно от команд приложения".into()),
    }
}

// Subscribe before application.run so a cold-start Apple event can wait for
// the main window. Never route external events into a dedicated MCP session.
pub(super) fn system_links(application: &gpui::Application) -> SystemLinks {
    let (tx, events) = async_channel::bounded(16);
    let links = SystemLinks {
        events,
        skipped: Arc::default(),
    };
    let skipped = links.skipped.clone();
    application.on_open_urls(move |urls| {
        let (batch, rejected) = system_batch(urls);
        if batch.is_empty() && rejected == 0 {
            return;
        }
        skipped.fetch_add(rejected, std::sync::atomic::Ordering::Relaxed);
        if let Err(e) = tx.try_send(batch) {
            skipped.fetch_add(e.into_inner().len(), std::sync::atomic::Ordering::Relaxed);
        }
    });
    links
}

pub(super) fn receive_links(rx: SystemLinks, w: &mut Window, cx: &mut Context<Desk>) {
    let main = w.window_handle();
    cx.spawn_in(w, async move |this, cx| {
        loop {
            if rx.events.is_empty() {
                let count = rx.skipped.swap(0, std::sync::atomic::Ordering::Relaxed);
                if count > 0 {
                    let _ = this.update(cx, |desk, cx| {
                        let message = desk.appearance.language.text(
                            "Пропущено запросов. Проверьте адреса и размер подборки",
                            "Requests skipped. Check addresses and selection size",
                        );
                        desk.status = format!("{message} · {count}");
                        cx.notify();
                    });
                }
            }
            let Ok(batch) = rx.events.recv().await else {
                break;
            };
            if batch.is_empty() {
                continue;
            }
            // Route the entire selection by its shared ancestor keys. Never
            // dispatch the first document while the rest are still unparsed.
            let args = system_arguments(batch);
            let request = system_event_request(&args);
            let mut keys = request
                .as_ref()
                .ok()
                .and_then(|req| req.window_keys(None).ok())
                .unwrap_or_default();
            let Ok((session, local)) = this.read_with(cx, |desk, _| {
                (
                    desk.vault_session.clone(),
                    desk.v
                        .window_key_index_with_id(&keys, &desk.workspace.uri_vault_id),
                )
            }) else {
                break;
            };
            // Finder can deliver to a parent vault while a nested vault is
            // already open elsewhere. Only ask for more specific matches.
            if let Some(index) = local {
                keys.drain(..=index);
            }
            let request = if keys.is_empty() {
                request
            } else {
                let args = args.clone();
                let routed = cx
                    .background_executor()
                    .spawn(async move {
                        let req = request?;
                        let sent = relay::forward_event(keys, local.is_some(), &args)?;
                        Ok::<_, String>((sent, req))
                    })
                    .await;
                match routed {
                    Ok((true, _)) => continue,
                    Ok((false, req)) => Ok(req),
                    Err(error) => Err(error),
                }
            };
            // Serialize separate events while a cold start is loading.
            let (done, completion) = async_channel::bounded(1);
            if main
                .update(cx, |_, w, cx| {
                    this.update(cx, |desk, cx| {
                        if !std::sync::Arc::ptr_eq(&session, &desk.vault_session) {
                            desk.status = "Хранилище изменилось. Откройте ссылку повторно.".into();
                            cx.notify();
                            return;
                        }
                        desk.daily_pending = false;
                        let result = request
                            .and_then(|req| desk.system_request(req, Some((args, done)), w, cx));
                        if let Err(message) = result {
                            desk.status = message;
                        }
                        cx.notify();
                    })
                })
                .is_err()
            {
                break;
            }
            let _ = completion.recv().await;
        }
    })
    .detach();
}

impl Desk {
    fn system_request(
        &mut self,
        req: Request,
        event: Option<(Vec<String>, async_channel::Sender<()>)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.opening_vault.is_some()
            || self.mcp_dialog_open()
            || self.recovery_in_progress()
            || self.jump_busy(cx)
        {
            return Err(self
                .appearance
                .language
                .text(
                    "Завершите действие и откройте ссылку повторно",
                    "Finish the current operation and reopen the link",
                )
                .into());
        }
        #[cfg(target_os = "macos")]
        if let Some(main) = objc2::MainThreadMarker::new()
            && let Some(window) = crate::placement::appkit_window(w, main)
            && window.isMiniaturized()
        {
            window.deminiaturize(None);
        }
        w.activate_window();
        if matches!(req.action, Action::ChooseVault) {
            return self.show_vault_manager(cx);
        }
        if self.v.name().is_none() {
            let (args, done) = event.ok_or("Хранилище закрыто")?;
            let Some(folder) = rfd::FileDialog::new()
                .set_title(self.appearance.language.text(
                    "Выберите хранилище для ссылки",
                    "Select a vault for this link",
                ))
                .pick_folder()
            else {
                let _ = done.try_send(());
                return Ok(());
            };
            self.begin_system_launch(folder, req, args, done, w, cx);
            return Ok(());
        }
        if let Some(file) = req.explorer_document()
            && (self.v.explorer_needs_scan(file)? || self.explorer.count() != 0)
        {
            self.explorer.push(req)?;
            self.status = self
                .appearance
                .language
                .text(
                    "Обновляем список файлов…  ·  Esc для отмены",
                    "Refreshing files…  ·  Esc to cancel",
                )
                .into();
            return Ok(());
        }
        self.apply_request(req, w, cx)
    }

    pub(super) fn reference_path(&self) -> Option<String> {
        self.visible_note()
            .map(|t| t.n.path.clone())
            .or_else(|| self.active_file_path())
            .filter(|path| self.v.document_kind_at(path).is_some())
    }

    pub(super) fn copy_document_command(&mut self, path: &str, cmd: &Cmd, cx: &mut Context<Self>) {
        match cmd {
            Cmd::CopyUri | Cmd::CopyObsidianUri => {
                self.copy_uri(path, matches!(cmd, Cmd::CopyObsidianUri), cx)
            }
            Cmd::CopyVaultPath | Cmd::CopyNoteLink => {
                self.copy_note_reference(path, matches!(cmd, Cmd::CopyNoteLink), cx)
            }
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn copy_uri(&mut self, path: &str, obsidian: bool, cx: &mut Context<Self>) {
        self.try_copy_uri(path, obsidian, cx);
    }

    pub(super) fn try_copy_uri(
        &mut self,
        path: &str,
        obsidian: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let lang = self.appearance.language;
        let uri = self.v.document_uri(path, obsidian);
        let copied = uri.is_some();
        self.status = if let Some(uri) = uri {
            cx.write_to_clipboard(ClipboardItem::new_string(uri));
            if obsidian {
                lang.text("URI Obsidian скопирован", "Obsidian URI copied")
            } else {
                lang.text("URI CheKakObs скопирован", "CheKakObs URI copied")
            }
        } else {
            lang.text("Ссылка на документ недоступна", "Document URI unavailable")
        }
        .into();
        copied
    }
    pub(super) fn launch(
        &mut self,
        req: Result<Request, String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = req.and_then(|r| self.apply_request(r, w, cx)) {
            self.status = e
        }
        cx.notify();
    }
    pub(super) fn open_base_link_window(
        &mut self,
        path: String,
        link: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(name) = vault::bases::view_fragment(link)? {
            self.v.check_base_view_name(&path, &name)?;
            self.launch_base_view(path, name, true, w, cx)
        } else {
            self.open_quick_file(&path, true, w, cx)
        }
    }

    fn launch_base_view(
        &mut self,
        path: String,
        name: String,
        separate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.launch_base_choice(path, None, Some(name), separate, w, cx)
    }

    pub(super) fn launch_base_choice(
        &mut self,
        path: String,
        index: Option<usize>,
        name: Option<String>,
        separate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.workspace.bases
            || self.file_openings.contains_key(&path)
            || !self.guard_file_edit(cx)
        {
            return Err("Включите Bases и завершите действие с файлом".into());
        }
        if let Some(link) = self.files_out.get(&path) {
            let opened = link.window.update(cx, |_, win, cx| {
                link.view.update(cx, |child, cx| {
                    if child.mcp_dialog_open() || child.jump_busy(cx) || !child.guard_file_edit(cx)
                    {
                        return false;
                    }
                    child.open_base_selection(path.clone(), index, name, win, cx);
                    win.activate_window();
                    true
                })
            });
            return if matches!(opened, Ok(true)) {
                Ok(())
            } else {
                Err("Окно базы занято".into())
            };
        }
        if separate {
            if index.is_some() {
                self.open_base_selection(path.clone(), index, None, w, cx);
                if self.active_file_path().as_deref() != Some(&path) {
                    return Err(self.status.clone());
                }
            } else {
                self.open_quick_file(&path, false, w, cx)?;
            }
            self.detach_file_at(path.clone(), None, name, w, cx);
            if !self.file_openings.contains_key(&path) {
                return Err("Не удалось открыть представление в отдельном окне".into());
            }
        } else {
            self.open_base_selection(path.clone(), index, name, w, cx);
            if self.active_file_path().as_deref() != Some(&path) {
                return Err(self.status.clone());
            }
        }
        Ok(())
    }

    fn show_vault_manager(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.v.name().is_none() {
            self.start_vaults = self.v.recent_vaults()?;
            cx.notify();
            return Ok(());
        }
        // Keep the current workspace and unsaved buffers in their original process.
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        std::process::Command::new(exe)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn launch_template_preview(
        &mut self,
        source: String,
        target: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || !self.workspace.journal.templates
            || !self.v.contains_note(&source)
        {
            return Err("Проверьте доступность шаблона и завершите текущее действие".into());
        }
        let stale = "Вернитесь в активный редактор и повторите команду";
        let tab = self.tabs.iter().find(|t| t.n.path == target).ok_or(stale)?;
        let id = tab.e.entity_id();
        if let Some(window) = tab.popout {
            if self
                .window_tab(window)
                .is_none_or(|t| t.e.entity_id() != id)
            {
                return Err(stale.into());
            }
            // The child picker needs the desk and its main window. Release
            // both before re-entering the regular popout command flow.
            let session = Arc::downgrade(&self.vault_session);
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, child, cx| {
                    if session.upgrade().is_some()
                        && let Ok(view) = Root::read(child, cx)
                            .view()
                            .clone()
                            .downcast::<popout::Popout>()
                    {
                        view.update(cx, |p, cx| p.preview_cli_template(id, &source, child, cx));
                    }
                });
            });
            return Ok(());
        }
        if self
            .tabs
            .get(self.active)
            .is_none_or(|t| t.e.entity_id() != id)
            || self.special_view()
            || self.preview()
            || self.graph.is_some()
        {
            return Err(stale.into());
        }
        self.journal_action(Cmd::Templates, w, cx)?;
        self.pick_main_template(&source, true, w, cx)
    }

    fn apply_request(
        &mut self,
        req: Request,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.daily_pending = false;
        let name = self.v.name().ok_or("Хранилище не открыто")?;
        req.check_vault(Some(&name), &self.workspace.uri_vault_id)?;
        match req.action {
            Action::ChooseVault => return self.show_vault_manager(cx),
            Action::Hook(hook) => return self.hook_address(&hook, cx),
            Action::Vault => (),
            Action::Documents(files) => {
                let mut scan = false;
                for file in &files {
                    scan |= self.v.explorer_needs_scan(file)?;
                }
                self.explorer.push_selection(files, scan)?;
                self.poll_explorer(w, cx);
                cx.notify();
            }
            Action::Command(id) => return self.launch_command(&id, &name, w, cx),
            Action::Bookmark(request) => return self.launch_bookmark(request, w, cx),
            Action::Publication(edit) => return self.launch_publication(edit, w, cx),
            Action::History(path) => return self.launch_history(path, w, cx),
            Action::TemplatePreview { source, target } => {
                return self.launch_template_preview(source, &target, w, cx);
            }
            Action::SyncHistory { root, path } => {
                return self.launch_sync_history(root, path, w, cx);
            }
            Action::Tab(tab) => return self.launch_tab(tab, w, cx),
            Action::Workspace(edit) => return self.launch_workspace_edit(edit, &name, w, cx),
            Action::Web { url, pane } => return self.launch_web(&url, pane, &name, w, cx),
            Action::Open {
                file,
                exact,
                absolute,
                pane,
            } => {
                let (path, link, kind) = self.v.resolve_desktop_launch(&file, exact, absolute)?;
                if kind != "markdown" {
                    if let Some(down) = pane.split_direction() {
                        if matches!(kind, "video" | "audio") {
                            return self.split_media_at(
                                path,
                                vault::MediaTime::parse(&link)?,
                                down,
                                w,
                                cx,
                            );
                        }
                        // Resolve the destination before changing the layout. An explicit
                        // fragment overrides the cloned position only in the new group.
                        let page = (kind == "pdf" && !link.is_empty())
                            .then(|| vault::PdfTarget::new(path.clone()).fragment(&link))
                            .transpose()?;
                        let view = (kind == "base" && !link.is_empty())
                            .then(|| {
                                vault::bases::view_fragment(&link)?
                                    .ok_or_else(|| "Укажите представление".to_owned())
                            })
                            .transpose()?;
                        self.quick_file_split(&path, down, w, cx)?;
                        if let Some(target) = page {
                            self.show_pdf(target, false, w, cx);
                        } else if let Some(name) = view {
                            self.open_base_selection(path, None, Some(name), w, cx);
                        }
                        return Ok(());
                    }
                    if matches!(pane, Pane::Tab) {
                        // Shell file associations use Tab implicitly. Preserve their
                        // ability to focus the only open copy in a separate window.
                        if exact
                            && absolute
                            && self.files_out.contains_key(&path)
                            && !self.can_open_document_tab(&path)
                        {
                            return self.open_quick_file(&path, false, w, cx);
                        }
                        return self.document_tab_at(path, &link, w, cx);
                    }
                    let separate = matches!(pane, Pane::Window);
                    if kind == "audio" {
                        let time = vault::MediaTime::parse(&link)?.selection();
                        return self.launch_audio_at(path, time, w, cx);
                    }
                    if kind == "video" {
                        return self.launch_video_at(
                            &path,
                            vault::MediaTime::parse(&link)?,
                            separate,
                            w,
                            cx,
                        );
                    }
                    if !link.is_empty() && kind == "pdf" {
                        let target = vault::PdfTarget::new(path).fragment(&link)?;
                        self.follow_pdf(target, separate, w, cx);
                        return Ok(());
                    }
                    if !link.is_empty() && kind == "base" {
                        let name =
                            vault::bases::view_fragment(&link)?.ok_or("Укажите представление")?;
                        return self.launch_base_view(path, name, separate, w, cx);
                    }
                    return self.open_quick_file(&path, separate, w, cx);
                }
                let cmd = match pane {
                    Pane::Window => {
                        return self.note_window_at(
                            &path,
                            (!link.is_empty()).then_some(link),
                            w,
                            cx,
                        );
                    }
                    Pane::Split => Cmd::FollowSplit(path, link, false),
                    Pane::Down => Cmd::FollowSplit(path, link, true),
                    Pane::Tab => Cmd::FollowBeside(path, link),
                    Pane::Default => Cmd::Follow(path, link),
                };
                self.action(cmd, w, cx)
            }
            Action::New(mut req) => {
                if req.needs_clipboard() {
                    let Some(plan) = self.clipboard_capture(&mut req, w, cx)? else {
                        return Ok(());
                    };
                    return self.show_uri_review(req, plan, None, w, cx);
                }
                let plan = self.capture_plan(&req, cx)?;
                if plan.operation == "open" {
                    self.apply_request(
                        Request {
                            vault: None,
                            action: Action::Open {
                                file: plan.path.clone(),
                                exact: true,
                                absolute: false,
                                pane: plan.pane,
                            },
                        },
                        w,
                        cx,
                    )?;
                    self.offer_callback(req.success.as_ref(), &plan.path, cx);
                    return Ok(());
                }
                self.show_uri_review(req, plan, None, w, cx)?;
            }
            Action::Search(term) => {
                if !self.workspace.search_enabled {
                    return Err("Поиск выключен".into());
                }
                self.visit_mark(
                    vault::Bookmark::Search {
                        term,
                        case_sensitive: false,
                    },
                    w,
                    cx,
                )
            }
            action @ (Action::Daily | Action::Unique) => {
                let (cmd, title) = if matches!(action, Action::Daily) {
                    (
                        Cmd::Today,
                        "Открыть сегодняшнюю заметку и создать её при отсутствии?",
                    )
                } else {
                    (Cmd::UniqueNote, "Создать уникальную заметку?")
                };
                if !self.enabled(&cmd) {
                    return Err("Модуль заметок выключен".into());
                }
                if rfd::MessageDialog::new()
                    .set_title("CheKakObs")
                    .set_description(format!("{title}\nХранилище «{name}»"))
                    .set_buttons(rfd::MessageButtons::OkCancel)
                    .show()
                    == rfd::MessageDialogResult::Ok
                {
                    self.action(cmd, w, cx)
                }
            }
        }
        Ok(())
    }
}

impl Desk {
    pub(crate) fn mcp_uri(
        &mut self,
        name: &str,
        args: &serde_json::Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use serde_json::json;
        let raw = args["uri"].as_str().ok_or("Missing URI")?;
        let mut req = external_request(raw).map_err(|_| "Invalid or unsupported URI")?;
        let vault = self.v.name().ok_or("No vault open")?;
        req.check_vault(Some(&vault), &self.workspace.uri_vault_id)
            .map_err(|_| "Different vault")?;
        let mut stamp = String::new();
        if let Action::New(request) = &mut req.action
            && request.timestamp().is_some()
        {
            if name == "desktop_open_uri" {
                let ms = args["token"]
                    .as_str()
                    .and_then(|token| token.get(..16))
                    .and_then(|s| i64::from_str_radix(s, 16).ok())
                    .ok_or("Invalid URI token")?;
                request
                    .restore_timestamp(ms)
                    .map_err(|_| "Refresh desktop_uri preview")?;
            }
            stamp = format!("{:016x}", request.timestamp().unwrap());
        }
        let mut capture = None;
        let mut plan = match &req.action {
            Action::Hook(hook) => self
                .hook_preview(hook)
                .map_err(|_| "No active Markdown note")?,
            Action::ChooseVault => json!({"action":"choose-vault","newWindow":true}),
            Action::New(request) if request.needs_clipboard() => {
                let path = self
                    .clipboard_target(request)
                    .map_err(|_| "Invalid clipboard destination")?;
                json!({"action":request.action_name(),"path":path,"clipboard":true,"paneType":request.pane().name(),"callback":request.success.as_ref().map(|c|c.endpoint()),"consentRequired":true,"reviewRequired":true})
            }
            Action::New(request) => {
                let prepared = self.capture_plan(request, cx).map_err(
                    |_| "Cannot prepare URI note. Check path, heading, open buffers and mode.",
                )?;
                let data = capture::details(&prepared);
                if prepared.operation != "open" {
                    capture = Some(prepared);
                }
                data
            }
            Action::Open {
                file,
                exact,
                absolute,
                pane,
            } => {
                let (path, fragment, kind) = self
                    .v
                    .resolve_desktop_launch(file, *exact, *absolute)
                    .map_err(|_| "Document not found, outside this vault or ambiguous")?;
                if kind == "canvas" && !self.workspace.canvas
                    || kind == "base" && !self.workspace.bases
                {
                    return Err("Enable the corresponding core module first");
                }
                if kind != "markdown"
                    && pane.split_direction().is_some()
                    && !self.can_split_quick_file(&path)
                {
                    return Err("Cannot split this document. Check module, window and group state");
                }
                let mode = pane.name();
                let mut target = json!({"action":"open","path":path,"fragment":fragment,
                    "documentType":kind,"paneType":mode});
                let mut time = vault::MediaTime::default();
                if matches!(kind, "audio" | "video") {
                    time = vault::MediaTime::parse(&fragment).map_err(|_| "Invalid media range")?;
                    let (start, end) = time.milliseconds();
                    target["explicitTime"] = json!(time.is_explicit());
                    target["startMs"] = json!(start);
                    target["endMs"] = json!(end);
                }
                if matches!(pane, Pane::Tab) {
                    if let Some(behavior) = self.document_tab_behavior(&path) {
                        target["effectivePaneType"] = json!("tab");
                        target["tabBehavior"] = json!(behavior);
                    } else if *exact && *absolute && self.files_out.contains_key(&path) {
                        target["effectivePaneType"] = json!("window");
                    } else {
                        return Err("Tab unavailable. Use a split or dock the file first");
                    }
                    if matches!(kind, "image" | "audio" | "video") {
                        target["suspended"] = json!(false);
                    }
                } else if pane.split_direction().is_some() {
                    target["effectivePaneType"] = json!(mode);
                    if matches!(kind, "image" | "audio" | "video") {
                        target["suspended"] = json!(false);
                    }
                } else if matches!(kind, "image" | "audio") {
                    target["effectivePaneType"] = json!("window");
                } else if kind == "video" {
                    let (detached, suspended) =
                        self.video_launch_state(&path, time, matches!(pane, Pane::Window));
                    target["suspended"] = json!(suspended);
                    target["effectivePaneType"] = json!(if detached { "window" } else { "tab" });
                }
                if !fragment.is_empty() && kind == "pdf" {
                    let pdf = vault::PdfTarget::new(path.clone())
                        .fragment(&fragment)
                        .map_err(|_| "Invalid PDF location")?;
                    target["page"] = json!(pdf.page);
                } else if !fragment.is_empty() && kind == "base" {
                    target["baseView"] = json!(
                        vault::bases::view_fragment(&fragment).map_err(|_| "Invalid view name")?
                    );
                }
                target["documentUris"] = json!({"chekakobs":self.v.document_uri(&path, false),
                    "obsidian":self.v.document_uri(&path, true)});
                if kind == "markdown" {
                    target["noteUris"] = target["documentUris"].clone();
                }
                target
            }
            Action::Search(query) if self.workspace.search_enabled => {
                json!({"action":"search","query":query})
            }
            Action::Search(_) => return Err("Search disabled"),
            Action::Vault => json!({"action":"vault"}),
            _ => return Err("Use desktop_execute for daily or unique notes"),
        };
        if let Some(selector) = req.vault.as_deref() {
            plan["vaultMatch"] = json!(if selector == vault { "name" } else { "id" });
        }
        let session = format!("{:p}", std::sync::Arc::as_ptr(&self.vault_session));
        let placement =
            matches!(plan["paneType"].as_str(), Some("split" | "down" | "tab")).then(|| {
                json!([
                    self.document_pane_signature(),
                    self.grid.group_order(),
                    format!("{:p}", std::sync::Arc::as_ptr(&self.main_links[0].group)),
                    self.split.as_ref().map(|p| p.state.second_active),
                    self.active_file_path()
                ])
            });
        let hash = crate::mcp_session::digest_hex(
            &json!([session, raw, stamp, plan, placement]).to_string(),
        );
        let token = format!("{stamp}{}", &hash[stamp.len()..]);
        if name == "desktop_uri" {
            plan["token"] = json!(token);
            return Ok(plan);
        }
        if args["token"] != token {
            return Err("URI target changed. Refresh desktop_uri.");
        }
        if self.mcp_dialog_open() || self.recovery_in_progress() || self.jump_busy(cx) {
            return Err("Finish current operation before opening the URI");
        }
        if let Action::New(request) = &mut req.action
            && request.needs_clipboard()
        {
            let Some(prepared) = self
                .clipboard_capture(request, w, cx)
                .map_err(|_| "Clipboard capture unavailable. Refresh desktop_uri")?
            else {
                return Ok(json!({"cancelled":true,"saved":false}));
            };
            if plan["path"] != prepared.path {
                return Err("Destination changed. Refresh desktop_uri");
            }
            let Action::New(request) = req.action else {
                unreachable!()
            };
            self.show_uri_review(request, prepared, None, w, cx)
                .map_err(|_| "Cannot open clipboard review")?;
            return Ok(json!({"reviewRequired":true,"saved":false}));
        }
        if let Some(plan) = capture {
            let Action::New(request) = req.action else {
                return Err("Expected new URI");
            };
            self.show_uri_review(request, plan, None, w, cx)
                .map_err(|_| "Cannot open review")?;
            return Ok(json!({"reviewRequired":true,"saved":false}));
        }
        if let Action::New(request) = &req.action {
            let checked = self
                .capture_plan(request, cx)
                .map_err(|_| "Refresh desktop_uri")?;
            if capture::details(&checked) != plan || checked.operation != "open" {
                return Err("Refresh desktop_uri");
            }
        }
        self.apply_request(req, w, cx)
            .map_err(|_| "URI action unavailable")?;
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
