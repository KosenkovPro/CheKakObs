use super::*;
mod capture;
pub(super) use capture::UriReview;
use std::path::PathBuf;
use vault::launch::{Action, Pane, Request, is_uri};

pub(super) fn start() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1).peekable();
    let first = args.peek().and_then(|s| s.to_str()).unwrap_or_default();
    let folder = if first == "--open-uri" {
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
        return start_request(None, Some(Request::uri(&raw)?));
    } else if first == "--vault" {
        args.next();
        Some(PathBuf::from(
            args.next()
                .filter(|s| !s.is_empty())
                .ok_or("Укажите папку после --vault")?,
        ))
    } else if is_uri(first)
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
    let request = match args.as_slice() {
        [] => None,
        [raw] if is_uri(raw) => Some(Request::uri(raw)?),
        _ => Some(Request::cli(&args)?),
    };
    start_request(folder, request)
}

fn start_request(folder: Option<PathBuf>, request: Option<Request>) -> Result<(), String> {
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
    run_with(folder, request);
    Ok(())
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
            if raw.len() <= 32768 && system_uri(&raw) && tx.try_send(raw).is_err() {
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
                            Request::uri(&raw).and_then(|req| desk.system_request(req, w, cx));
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
            self.enter_vault(vault, w, cx);
        }
        self.apply_request(req, w, cx)
    }

    pub(super) fn copy_uri(&mut self, path: &str, obsidian: bool, cx: &mut Context<Self>) {
        self.try_copy_uri(path, obsidian, cx);
    }

    pub(super) fn try_copy_uri(&mut self, path: &str, obsidian: bool, cx: &mut Context<Self>) -> bool {
        let lang = self.appearance.language;
        let uri = if obsidian {
            self.v.obsidian_note_uri(path)
        } else {
            self.v.note_uri(path)
        };
        let copied = uri.is_some();
        self.status = if let Some(uri) = uri {
            cx.write_to_clipboard(ClipboardItem::new_string(uri));
            if obsidian {
                lang.text("URI Obsidian скопирован", "Obsidian URI copied")
            } else {
                lang.text("URI CheKakObs скопирован", "CheKakObs URI copied")
            }
        } else {
            lang.text("Заметка недоступна", "Note unavailable")
        }.into();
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
                let (path, link) = self.v.resolve_launch(&file, exact, absolute)?;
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
                self.show_uri_review(req, plan, w, cx)?;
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
        let mut req = Request::uri(raw).map_err(|_| "Invalid or unsupported URI")?;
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
                let (path, fragment) = self
                    .v
                    .resolve_launch(file, *exact, *absolute)
                    .map_err(|_| "Note not found, outside this vault or ambiguous")?;
                let mode = match pane {
                    Pane::Default => "default",
                    Pane::Tab => "tab",
                    Pane::Split => "split",
                    Pane::Window => "window",
                };
                json!({"action":"open","path":path,"fragment":fragment,"paneType":mode,
                    "noteUris":{"chekakobs":self.v.note_uri(&path),"obsidian":self.v.obsidian_note_uri(&path)}})
            }
            Action::Search(query) if self.workspace.search_enabled => {
                json!({"action":"search","query":query})
            }
            Action::Search(_) => return Err("Search disabled"),
            Action::Vault => json!({"action":"vault"}),
            _ => return Err("Use desktop_execute for daily or unique notes"),
        };
        let session = format!("{:p}", std::sync::Arc::as_ptr(&self.vault_session));
        let hash = crate::mcp_session::digest_hex(&json!([session, raw, stamp, plan]).to_string());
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
            self.show_uri_review(request, plan, w, cx)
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
