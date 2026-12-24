use super::*;
use std::path::PathBuf;
use vault::launch::{Action, Pane, Request, is_uri};

pub(super) fn start() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1).peekable();
    let first = args.peek().and_then(|s| s.to_str()).unwrap_or_default();
    let folder = if first == "--vault" {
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

impl Desk {
    pub(super) fn copy_uri(&mut self, path: &str, cx: &mut Context<Self>) {
        if let Some(uri) = self.v.note_uri(path) {
            cx.write_to_clipboard(ClipboardItem::new_string(uri));
            self.status = "URI заметки скопирован".into();
        }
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
        let name = self.v.name().ok_or("Хранилище не открыто")?;
        req.check_name(Some(&name))?;
        match req.action {
            Action::Vault => (),
            Action::Open { file, exact, pane } => {
                let (path, link) = self.v.launch_target(&file, exact)?;
                let cmd = match pane {
                    Pane::Window => Cmd::FollowWindow(path, link),
                    Pane::Split => {
                        if !self.tabs.iter().any(|t| t.n.path == path) {
                            self.action(Cmd::Open(path.clone()), w, cx);
                            if !self.at_note(&path) {
                                return Ok(());
                            }
                        }
                        Cmd::FollowSplit(path, link)
                    }
                    Pane::Tab => Cmd::FollowBeside(path, link),
                    Pane::Default => Cmd::Follow(path, link),
                };
                self.action(cmd, w, cx)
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
