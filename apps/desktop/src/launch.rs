use super::*;
mod capture;
mod explorer;
pub(crate) use explorer::{Queue as ExplorerQueue, wait_for_scan};
#[cfg(windows)]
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
        if args.next().is_some() {
            return Err("Ожидается один документ или ссылка".into());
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
        || matches!(first, "open" | "search" | "daily" | "unique")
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

fn parse_request(args: &[String]) -> Result<Option<Request>, String> {
    Ok(match args {
        [] => None,
        [raw] if file_uri(raw) => Some(Request::document_uri(raw)?),
        [raw] if absolute_document(raw) => Some(Request::document(raw)?),
        [raw] if is_uri(raw) => Some(Request::uri(raw)?),
        _ => Some(Request::cli(args)?),
    })
}

fn start_request(
    folder: Option<PathBuf>,
    request: Option<Request>,
    _args: &[String],
) -> Result<(), String> {
    #[cfg(windows)]
    if folder.is_none()
        && let Some(req) = &request
        && relay::forward(req, None, _args)?
    {
        return Ok(());
    }
    let folder = if let Some(req) = &request {
        let Some(path) = folder.or_else(|| {
            rfd::FileDialog::new()
                .set_title("Выберите хранилище для команды CheKakObs")
                .pick_folder()
        }) else {
            return Ok(());
        };
        req.check_name(path.file_name().and_then(|n| n.to_str()))?;
        Some(path)
    } else {
        folder
    };
    #[cfg(windows)]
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
            if request.is_some() { _args } else { &open },
        )? {
            let initial = startup.map(|guard| (selected, guard));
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

// Subscribe before application.run so a cold-start Apple event can wait for
// the main window. Never route external events into a dedicated MCP session.
pub(super) fn system_links(application: &gpui::Application) -> async_channel::Receiver<String> {
    let (tx, rx) = async_channel::bounded(16);
    application.on_open_urls(move |urls| {
        for raw in urls {
            if raw.len() <= 32768
                && (system_uri(&raw) || file_uri(&raw))
                && tx.try_send(raw).is_err()
            {
                break;
            }
        }
    });
    rx
}

pub(super) fn receive_links(
    rx: async_channel::Receiver<String>,
    w: &mut Window,
    cx: &mut Context<Desk>,
) {
    let main = w.window_handle();
    cx.spawn_in(w, async move |this, cx| {
        while let Ok(raw) = rx.recv().await {
            if main
                .update(cx, |_, w, cx| {
                    this.update(cx, |desk, cx| {
                        desk.daily_pending = false;
                        let result =
                            external_request(&raw).and_then(|req| desk.system_request(req, w, cx));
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
        }
    })
    .detach();
}

impl Desk {
    fn system_request(
        &mut self,
        req: Request,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.mcp_dialog_open() || self.recovery_in_progress() || self.jump_busy(cx) {
            return Err(self
                .appearance
                .language
                .text(
                    "Завершите действие и откройте ссылку повторно",
                    "Finish the current operation and reopen the link",
                )
                .into());
        }
        w.activate_window();
        if self.v.name().is_none() {
            let Some(folder) = rfd::FileDialog::new()
                .set_title(self.appearance.language.text(
                    "Выберите хранилище для ссылки",
                    "Select a vault for this link",
                ))
                .pick_folder()
            else {
                return Ok(());
            };
            req.check_name(folder.file_name().and_then(|s| s.to_str()))?;
            let vault = Vault::open(&folder)?;
            req.check_name(vault.name().as_deref())?;
            if let Action::Open {
                file,
                absolute: true,
                exact: true,
                ..
            } = &req.action
            {
                vault.resolve_desktop_launch(file, true, true)?;
            }
            self.enter_vault(vault, w, cx);
        }
        #[cfg(windows)]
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

    fn apply_request(
        &mut self,
        req: Request,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.daily_pending = false;
        let name = self.v.name().ok_or("Хранилище не открыто")?;
        req.check_name(Some(&name))?;
        match req.action {
            Action::Vault => (),
            Action::Open {
                file,
                exact,
                absolute,
                pane,
            } => {
                let (path, link, kind) = self.v.resolve_desktop_launch(&file, exact, absolute)?;
                if kind != "markdown" {
                    if matches!(pane, Pane::Split) {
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
                        self.quick_file_split(&path, false, w, cx)?;
                        if let Some(target) = page {
                            self.show_pdf(target, false, w, cx);
                        } else if let Some(name) = view {
                            self.open_base_selection(path, None, Some(name), w, cx);
                        }
                        return Ok(());
                    }
                    let separate = matches!(pane, Pane::Window);
                    if kind == "audio" {
                        let time = (!link.is_empty())
                            .then(|| vault::MediaTime::parse(&link))
                            .transpose()?;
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
                    Pane::Split => Cmd::FollowSplit(path, link),
                    Pane::Tab => Cmd::FollowBeside(path, link),
                    Pane::Default => Cmd::Follow(path, link),
                };
                self.action(cmd, w, cx)
            }
            Action::New(req) => {
                let plan = self.capture_plan(&req, cx)?;
                if plan.operation == "open" {
                    return self.apply_request(
                        Request {
                            vault: None,
                            action: Action::Open {
                                file: plan.path,
                                exact: true,
                                absolute: false,
                                pane: plan.pane,
                            },
                        },
                        w,
                        cx,
                    );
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
        req.check_name(Some(&vault))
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
                    && matches!(pane, Pane::Split)
                    && !self.can_split_quick_file(&path)
                {
                    return Err("Split requires a docked Canvas, Bases or PDF document");
                }
                let mode = match pane {
                    Pane::Default => "default",
                    Pane::Tab => "tab",
                    Pane::Split => "split",
                    Pane::Window => "window",
                };
                let mut target = json!({"action":"open","path":path,"fragment":fragment,
                    "documentType":kind,"paneType":mode});
                let mut time = vault::MediaTime::default();
                if matches!(kind, "audio" | "video") {
                    time = vault::MediaTime::parse(&fragment).map_err(|_| "Invalid media range")?;
                    let (start, end) = time.milliseconds();
                    target["startMs"] = json!(start);
                    target["endMs"] = json!(end);
                }
                if matches!(kind, "image" | "audio") {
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
        let session = format!("{:p}", std::sync::Arc::as_ptr(&self.vault_session));
        let split = (plan["paneType"] == "split").then(|| {
            json!([
                self.document_pane_signature(),
                self.grid.group_order(),
                format!("{:p}", std::sync::Arc::as_ptr(&self.main_links[0].group)),
                self.split.as_ref().map(|p| p.state.second_active),
                self.active_file_path()
            ])
        });
        let hash =
            crate::mcp_session::digest_hex(&json!([session, raw, stamp, plan, split]).to_string());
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
            req.action = Action::Open {
                file: checked.path,
                exact: true,
                absolute: false,
                pane: checked.pane,
            };
        }
        self.apply_request(req, w, cx)
            .map_err(|_| "URI action unavailable")?;
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
