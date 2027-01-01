use super::{Args, BTreeMap, Output, Result, Value, VaultReader, json};
use vault::properties::property_values;

// Keep top-level properties unchanged. Additional paths are exactly the
// unambiguous scalar/list projections accepted by the property panel.
fn inventory(body: &str, nested: bool) -> Result<BTreeMap<String, Value>> {
    let mut all = property_values(body)?;
    if nested
        && all.values().any(Value::is_object)
        && let Ok(fields) = vault::properties::panel_fields(body)
    {
        let groups = vault::properties::group_paths(&fields);
        let leaves = fields.iter().map(|f| f.key.as_str());
        for path in groups.into_iter().chain(leaves).filter(|k| k.contains('.')) {
            let mut keys = path.split('.');
            let root = all
                .get(keys.next().ok_or("Пустой ключ")?)
                .ok_or("Нет свойства")?;
            let value = keys
                .try_fold(root, |node, key| node.get(key))
                .ok_or("Путь свойства изменился")?
                .clone();
            all.entry(path.to_owned()).or_insert(value);
        }
    }
    Ok(all)
}

fn position(s: &str) -> Result<usize> {
    s.parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .ok_or_else(|| "Нумерация элементов начинается с единицы".into())
}

pub(super) fn execute(a: &Args, reader: &mut VaultReader, out: &mut Output<'_>) -> Result<()> {
    if a.cmd == "properties:recovery" {
        let rows = reader.property_recovery_status()?;
        if !out.total {
            for (journal, path, state) in &rows {
                out.row(&format!("{journal}\t{state}\t{path:?}"), || {
                    json!({"journal":journal,"path":path,"recoveryState":state,"needsRestore":state=="applied"})
                })?;
            }
        }
        return out.finish(rows.len());
    }
    let name = a.get("name").map(str::to_lowercase);
    let nested = a.has("nested") || name.as_ref().is_some_and(|s| s.contains('.'));
    if a.cmd == "property:read" {
        let name = name.ok_or("Укажите name=имя_свойства")?;
        let (path, body) = a.note(reader)?;
        let all = inventory(&body, nested).map_err(|e| format!("{path} · {e}"))?;
        let value = all
            .iter()
            .find(|(k, _)| k.to_lowercase() == name)
            .map(|(_, v)| v)
            .ok_or("Свойство не найдено")?;
        let value = match a.get("index") {
            Some(raw) => value
                .as_array()
                .ok_or("Свойство не является списком")?
                .get(position(raw)?)
                .ok_or("Нет такого элемента списка")?,
            None => value,
        };
        if a.format == "text"
            && let Value::String(s) = value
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
        for (key, value) in inventory(&body, nested).map_err(|e| format!("{path} · {e}"))? {
            rows.insert(key.to_lowercase(), (key, 1usize, value));
        }
    } else {
        reader.refresh(|| false)?;
        for path in reader.paths() {
            let (body, _) = reader.read(path).map_err(|e| format!("{path} · {e}"))?;
            for key in inventory(&body, nested)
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
        "property:set" if a.has("index") => {
            if format.is_some() {
                return Err(
                    "При изменении элемента списка сохраняется его тип. Уберите type".into(),
                );
            }
            PropertyOperation::SetItem(
                position(a.get("index").ok_or("Укажите index=N")?)?,
                value()?,
            )
        }
        "property:set" => PropertyOperation::Set(format, value()?),
        "property:append" => PropertyOperation::Append(value()?),
        "property:rename" => PropertyOperation::Rename(a.get("to").ok_or("Укажите to=новый_ключ")?),
        "property:convert" => PropertyOperation::Convert(format.ok_or("Укажите type=тип")?),
        "property:remove" => PropertyOperation::Remove(a.get("index").map(position).transpose()?),
        "property:move-field" => {
            PropertyOperation::MoveField(position(a.get("to").ok_or("Укажите to=M")?)?)
        }
        "property:move" => PropertyOperation::MoveItem {
            from: position(a.get("index").ok_or("Укажите index=N")?)?,
            to: position(a.get("to").ok_or("Укажите to=M")?)?,
        },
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
