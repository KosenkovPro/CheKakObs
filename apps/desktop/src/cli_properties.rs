use super::{Args, BTreeMap, Output, Result, Value, VaultReader, json};
use vault::properties::property_values;

pub(super) fn execute(a: &Args, reader: &mut VaultReader, out: &mut Output<'_>) -> Result<()> {
    let name = a.get("name").map(str::to_lowercase);
    if a.cmd == "property:read" {
        let name = name.ok_or("Укажите name=имя_свойства")?;
        let (path, body) = a.note(reader)?;
        let (_, value) = property_values(&body)
            .map_err(|e| format!("{path} · {e}"))?
            .into_iter()
            .find(|(k, _)| k.to_lowercase() == name)
            .ok_or("Свойство не найдено")?;
        if a.format == "text"
            && let Value::String(s) = &value
        {
            out.write(s)?;
            return out.write("\n");
        }
        return out.write(&format!("{value}\n"));
    }
    let frequency = match a.get("sort") {
        None | Some("name") => false,
        Some("count") => true,
        _ => return Err("Нужен sort=name или sort=count".into()),
    };
    let single = a.has("path") || a.has("file");
    let mut rows = BTreeMap::new();
    if single {
        let (path, body) = a.note(reader)?;
        for (key, value) in property_values(&body).map_err(|e| format!("{path} · {e}"))? {
            rows.insert(key.to_lowercase(), (key, 1usize, value));
        }
    } else {
        reader.refresh(|| false)?;
        for path in reader.paths() {
            let (body, _) = reader.read(path).map_err(|e| format!("{path} · {e}"))?;
            for key in property_values(&body)
                .map_err(|e| format!("{path} · {e}"))?
                .into_keys()
            {
                let folded = key.to_lowercase();
                if name.as_ref().is_some_and(|n| n != &folded) {
                    continue;
                }
                rows.entry(folded).or_insert((key, 0, Value::Null)).1 += 1;
            }
        }
    }
    if let Some(name) = name {
        let count = rows.get(&name).map_or(0, |row| row.1);
        return out.write(&format!("{count}\n"));
    }
    if out.total {
        return out.finish(rows.len());
    }
    let mut rows = rows.into_values().collect::<Vec<_>>();
    if frequency {
        rows.sort_by_key(|row| std::cmp::Reverse(row.1));
    }
    let counts = a.has("counts");
    let mapping = single || counts;
    if rows.is_empty() && a.format == "yaml" {
        return out.write(if mapping { "{}\n" } else { "[]\n" });
    }
    if out.json {
        out.write(if mapping { "{" } else { "[" })?;
    }
    for (i, (key, count, value)) in rows.into_iter().enumerate() {
        let encoded = json!(key).to_string();
        let data = if counts {
            count.to_string()
        } else {
            value.to_string()
        };
        match a.format.as_str() {
            "json" => {
                if i > 0 {
                    out.write(",")?;
                }
                out.write(&encoded)?;
                if mapping {
                    out.write(":")?;
                    out.write(&data)?;
                }
            }
            "tsv" => {
                out.write(&encoded[1..encoded.len() - 1])?;
                if mapping {
                    out.write("\t")?;
                    out.write(&data)?;
                }
                out.write("\n")?;
            }
            _ if mapping && encoded.len() > 900 => {
                out.write(&format!("? {encoded}\n: {data}\n"))?
            }
            _ if mapping => out.write(&format!("{encoded}: {data}\n"))?,
            _ => out.write(&format!("- {encoded}\n"))?,
        }
    }
    if out.json {
        out.write(if mapping { "}\n" } else { "]\n" })?;
    }
    Ok(())
}

pub(super) fn write_property(a: &Args, reader: &mut VaultReader) -> Result<()> {
    use std::io::{self, Write};
    use vault::properties::Format;
    use vault::{PropertyEdit, PropertyOperation};
    let format = match a.get("type") {
        None => None,
        Some("text") => Some(Format::Text),
        Some("number") => Some(Format::Number),
        Some("checkbox" | "boolean") => Some(Format::Boolean),
        Some("date") => Some(Format::Date),
        Some("datetime" | "date_time") => Some(Format::DateTime),
        Some("list") => Some(Format::List),
        _ => return Err("Нужен тип text, number, checkbox, date, datetime или list".into()),
    };
    let name = a.get("name").ok_or("Укажите name=имя_свойства")?;
    let value = || a.get("value").ok_or("Укажите value=значение");
    let op = match a.cmd.as_str() {
        "property:set" => PropertyOperation::Set(format, value()?),
        "property:append" => PropertyOperation::Append(value()?),
        "property:rename" => PropertyOperation::Rename(a.get("to").ok_or("Укажите to=новый_ключ")?),
        "property:convert" => PropertyOperation::Convert(format.ok_or("Укажите type=тип")?),
        "property:remove" => {
            let index = a
                .get("index")
                .map(|s| {
                    s.parse::<usize>()
                        .ok()
                        .and_then(|n| n.checked_sub(1))
                        .ok_or("Нумерация элементов начинается с единицы")
                })
                .transpose()?;
            PropertyOperation::Remove(index)
        }
        _ => return Err("Неизвестная операция свойства".into()),
    };
    let path = a.note_path(reader)?;
    let edit = PropertyEdit::prepare(reader, &path, name, op)?;
    let mut output = io::stdout().lock();
    if let Some(token) = a.get("confirm") {
        let revision = edit.commit(token)?;
        let result = if a.format == "json" {
            json!({"operation":a.cmd,"path":path,"name":name,"written":true,"revision":revision})
                .to_string()
        } else {
            format!("Записано · {path} · {name}")
        };
        return writeln!(output, "{result}")
            .map_err(|e| format!("Запись выполнена, ошибка вывода · {e}"));
    }
    let (line, before, after) = edit.preview();
    let result = if a.format == "json" {
        json!({"operation":a.cmd,"path":path,"name":name,"written":false,"token":edit.token(),
            "revision":edit.revision(),"line":line,"before":before,"after":after})
        .to_string()
    } else {
        format!(
            "Предпросмотр · {path} · строка {line}\nДо {before:?}\nПосле {after:?}\nДля записи повторите команду с confirm={}",
            edit.token()
        )
    };
    writeln!(output, "{result}").map_err(|e| e.to_string())
}
