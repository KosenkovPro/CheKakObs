use super::{Args, Result};
use serde_json::json;
use std::{
    io::{self, Read, Write},
    path::Path,
};
use vault::{NoteCapture, VaultReader};

pub(super) fn run(root: &Path, a: &Args, reader: &mut VaultReader) -> Result<()> {
    let operation = a.cmd.strip_prefix("daily:").unwrap_or(&a.cmd);
    let path = if operation != a.cmd {
        reader.daily_path(a.get("date"))?
    } else {
        match (a.get("file"), a.get("path")) {
            (Some(name), None) => {
                reader.refresh(|| false)?;
                reader.resolve_note(name)?
            }
            (None, Some(path)) => path.to_owned(),
            _ => return Err("Нужен один параметр file или path".into()),
        }
    };
    let spacing = (a.cmd != "create").then(|| a.get("spacing").unwrap_or("newline"));
    let change = if a.cmd == "template:insert" {
        NoteCapture::prepare_template(
            root,
            a.get("template")
                .ok_or("Укажите template=путь_шаблона.md")?,
            &path,
            a.has("prepend"),
            a.get("heading"),
            spacing,
            a.get("confirm"),
        )?
    } else {
        let content = match (a.get("content"), a.has("stdin")) {
            (Some(value), false) => value.to_owned(),
            (None, true) => {
                let mut input = String::new();
                let limit = 8 << 20;
                if io::stdin()
                    .lock()
                    .take(limit + 1)
                    .read_to_string(&mut input)
                    .map_err(|e| e.to_string())?
                    > limit as usize
                {
                    return Err("Принимается до 8 МиБ текста UTF-8".into());
                }
                input
            }
            (None, false) if a.cmd == "create" => String::new(),
            _ => return Err("Укажите либо content, либо stdin".into()),
        };
        NoteCapture::prepare(root, operation, &path, &content, a.get("heading"), spacing)?
    };
    let plan = change.plan();
    let mut output = io::stdout().lock();
    let json_output = a.format == "json";
    if let Some(token) = a.get("confirm") {
        change.commit(token)?;
        let result = if json_output {
            json!({"operation":a.cmd,"path":path,"written":true}).to_string()
        } else {
            format!("Записано · {path}")
        };
        return writeln!(output, "{result}")
            .map_err(|e| format!("Запись выполнена, ошибка вывода · {e}"));
    }
    let preview = if json_output {
        let mut data = json!({"operation":a.cmd,"path":path,"written":false,"token":change.token(),
            "revision":plan.revision,"line":plan.line,"offsetBytes":plan.offset,
            "heading":plan.heading,"spacing":spacing,"insert":plan.insert,
            "before":plan.before,"after":plan.after});
        if let Some(template) = a.get("template") {
            data["template"] = json!(template);
            data["placement"] = json!(plan.operation);
        }
        data.to_string()
    } else {
        format!(
            "Предпросмотр · {} · {} · строка {}\nДо вставки: {:?}\nВставка: {:?}\nПосле вставки: {:?}\nДля записи повторите команду с confirm={}",
            a.cmd,
            path,
            plan.line,
            plan.before,
            plan.insert,
            plan.after,
            change.token()
        )
    };
    writeln!(output, "{preview}").map_err(|e| e.to_string())
}

pub(super) fn task(root: &Path, a: &Args, reader: &mut VaultReader) -> Result<()> {
    use sha2::{Digest, Sha256};
    let json_output = a.format == "json";
    if !json_output && a.format != "text" {
        return Err("Для изменения задачи выберите format=text или format=json".into());
    }
    let modes = ["toggle", "done", "todo", "status"];
    let mut selected = modes.into_iter().filter(|k| a.has(k));
    let mode = selected.next().ok_or("Укажите действие для задачи")?;
    if selected.next().is_some() {
        return Err("Укажите только одно действие для задачи".into());
    }
    let status = match mode {
        "toggle" => None,
        "done" => Some('x'),
        "todo" => Some(' '),
        _ => {
            let mut chars = a.get("status").unwrap_or_default().chars();
            Some(
                chars
                    .next()
                    .filter(|_| chars.next().is_none())
                    .ok_or("Нужен один символ статуса")?,
            )
        }
    };
    let (path, line) = super::cli_inventory::task_target(a, reader)?;
    let (edit, source) = reader.task_proposal(&path, line, status)?;
    if mode == "done" && edit.before == "X" {
        return Err("Задача уже выполнена".into());
    }
    let bytes =
        serde_json::to_vec(&("ckobs-task-v1", mode, line, &edit)).map_err(|e| e.to_string())?;
    let token: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut output = io::stdout().lock();
    if let Some(confirm) = a.get("confirm") {
        if confirm != token {
            return Err("Изменились параметры или файл. Повторите предпросмотр".into());
        }
        let revision = vault::BodyEditor::open(root, reader)?.apply(&edit, || false)?;
        let result = if json_output {
            json!({"operation":"task","path":path,"line":line,"status":edit.after,"written":true,"revision":revision}).to_string()
        } else {
            format!("Записано · {path}:{line} · [{}]", edit.after)
        };
        return writeln!(output, "{result}")
            .map_err(|e| format!("Запись выполнена, ошибка вывода · {e}"));
    }
    let preview = if json_output {
        json!({"operation":"task","path":path,"line":line,"written":false,"token":token,
            "revision":edit.revision,"source":source,"before":edit.before,"after":edit.after})
        .to_string()
    } else {
        format!(
            "Предпросмотр · {path}:{line}\n{source:?}\n[{}] → [{}]\nДля записи повторите команду с confirm={token}",
            edit.before, edit.after
        )
    };
    writeln!(output, "{preview}").map_err(|e| e.to_string())
}
