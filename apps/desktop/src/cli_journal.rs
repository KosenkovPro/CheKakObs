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
                let path = a.get("path").ok_or("Укажите path=путь_шаблона.md")?;
                (path.to_owned(), r.template_content(path, a.get("target"))?)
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
            let plan = if a.cmd == "unique" {
                vault::JournalCreation::prepare_unique(r, a.get("confirm"))?
            } else {
                vault::JournalCreation::prepare(r, date, a.get("confirm"))?
            };
            let (path, template, content, token) = plan.preview();
            if let Some(confirm) = a.get("confirm") {
                let result = if json_output {
                    json!({"operation":a.cmd,"path":path,"written":true}).to_string()
                } else {
                    format!("Создано · {path}")
                };
                plan.commit(confirm)?;
                return writeln!(io::stdout().lock(), "{result}")
                    .map_err(|e| format!("Запись выполнена, ошибка вывода · {e}"));
            }
            if json_output {
                json!({"operation":a.cmd,"path":path,"template":template,"written":false,"insert":content,"token":token}).to_string()
            } else {
                format!(
                    "Предпросмотр · {path}\nШаблон {template:?}\nСодержимое {content:?}\nДля создания повторите команду с confirm={token}"
                )
            }
        }
        _ => return Err("Неизвестная команда журнала".into()),
    };
    writeln!(io::stdout().lock(), "{result}").map_err(|e| e.to_string())
}
