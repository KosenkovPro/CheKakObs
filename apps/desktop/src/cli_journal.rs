use super::{Args, Result, VaultReader, cli_capture};
use serde_json::json;
use std::{
    io::{self, Write},
    path::Path,
};

pub(super) fn run(root: &Path, a: &Args, r: &mut VaultReader) -> Result<()> {
    let json_output = a.format == "json";
    let date = a.get("date");
    let result = match a.cmd.as_str() {
        "daily:append" | "daily:prepend" => return cli_capture::run(root, a, r),
        "daily:path" | "random:path" => {
            let path = if a.cmd == "random:path" {
                r.random_path(&super::cli_files::prefix(a.get("folder"))?)?
            } else {
                r.daily_path(date)?
            };
            if json_output {
                json!({"path":path}).to_string()
            } else {
                path
            }
        }
        "daily:read" | "template:read" | "random:read" => {
            let (path, text) = if a.cmd == "random:read" {
                r.random_read(&super::cli_files::prefix(a.get("folder"))?)?
            } else if a.cmd == "daily:read" {
                let path = r.daily_path(date)?;
                r.select(&path)?;
                let (text, _) = r.read(&path)?;
                (path, text)
            } else {
                let path = match (a.get("name"), a.get("path")) {
                    (Some(name), None) => r.resolve_template(name)?,
                    (None, Some(path)) => path.to_owned(),
                    _ => return Err("Для чтения шаблона укажите name или path".into()),
                };
                let text = match (a.get("target"), a.get("title"), a.has("resolve")) {
                    (None, title, true) => r.template_resolved(&path, title.unwrap_or(""))?,
                    (target, None, false) => r.template_content(&path, target)?,
                    _ => return Err("Выберите target или resolve с необязательным title".into()),
                };
                (path, text)
            };
            if !json_output {
                return write!(io::stdout().lock(), "{text}").map_err(|e| e.to_string());
            }
            json!({"path":path,"text":text}).to_string()
        }
        "templates" => {
            let paths = r.template_paths()?;
            if a.has("total") {
                paths.len().to_string()
            } else if json_output {
                json!(paths).to_string()
            } else {
                paths.join("\n")
            }
        }
        "daily" | "unique" => {
            if a.cmd == "daily"
                && !a.has("confirm")
                && let Some(path) = r.existing_daily(date)?
            {
                let args = super::cli_open::note_args(a, &path)?;
                return super::cli_open::start(root, a, &args, Some(&path));
            }
            let plan = if a.cmd == "unique" {
                vault::JournalCreation::prepare_unique_with(
                    r,
                    a.get("name").unwrap_or(""),
                    a.get("content").unwrap_or(""),
                    a.get("confirm"),
                )?
            } else {
                vault::JournalCreation::prepare(r, date, a.get("confirm"))?
            };
            return finish_creation(root, a, plan);
        }
        _ => return Err("Неизвестная команда журнала".into()),
    };
    writeln!(io::stdout().lock(), "{result}").map_err(|e| e.to_string())
}

pub(super) fn finish_creation(root: &Path, a: &Args, plan: vault::JournalCreation) -> Result<()> {
    let (path, template, content, token) = plan.preview();
    let open = super::cli_open::after_write(a, path)?;
    if let Some(confirm) = a.get("confirm") {
        let path = path.to_owned();
        plan.commit(confirm)?;
        let result = super::cli_open::written(root, a, &path, open);
        return writeln!(io::stdout().lock(), "{result}")
            .map_err(|e| format!("Запись выполнена, ошибка вывода · {e}"));
    }
    let result = if a.format == "json" {
        json!({"operation":a.cmd,"path":path,"template":template,"written":false,"created":false,"willCreate":true,"insert":content,"token":token}).to_string()
    } else {
        format!(
            "Предпросмотр · {path}\nШаблон {template:?}\nСодержимое {content:?}\nДля создания повторите команду с confirm={token}"
        )
    };
    writeln!(io::stdout().lock(), "{result}").map_err(|e| e.to_string())
}
