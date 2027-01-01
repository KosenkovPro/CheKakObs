use super::{Args, BTreeMap, Output, Result, VaultReader, json};

pub(super) fn record(format: &str, fields: &[&str]) -> String {
    if format == "csv" {
        fields
            .iter()
            .map(|s| format!("\"{}\"", s.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(",")
    } else {
        fields
            .iter()
            .map(|s| {
                s.replace('\\', "\\\\")
                    .replace('\t', "\\t")
                    .replace('\r', "\\r")
                    .replace('\n', "\\n")
            })
            .collect::<Vec<_>>()
            .join("\t")
    }
}

fn line_number(value: &str) -> Result<usize> {
    value
        .parse()
        .ok()
        .filter(|n| *n > 0)
        .ok_or("Номер строки должен быть положительным целым числом".into())
}

pub(super) fn task_target(a: &Args, reader: &mut VaultReader) -> Result<(String, usize)> {
    if let Some(reference) = a.get("ref") {
        if a.has("file") || a.has("path") || a.has("line") {
            return Err("Параметр ref уже задаёт заметку и строку".into());
        }
        let (path, number) = reference
            .rsplit_once(':')
            .ok_or("Нужен ref=путь.md:строка")?;
        let line = line_number(number)?;
        reader.select(path)?;
        Ok((path.to_owned(), line))
    } else {
        let line = line_number(
            a.get("line")
                .ok_or("Укажите line=N или ref=путь.md:строка")?,
        )?;
        Ok((a.note_path(reader)?, line))
    }
}

pub(super) fn tasks(a: &Args, reader: &mut VaultReader, out: &mut Output<'_>) -> Result<()> {
    let single = a.cmd == "task";
    let (line, note) = if single {
        let (path, number) = task_target(a, reader)?;
        let (body, _) = reader.read(&path)?;
        (Some(number), Some((path, body)))
    } else if a.has("file") || a.has("path") {
        (None, Some(a.note(reader)?))
    } else {
        (None, None)
    };
    if ["todo", "done", "status"]
        .iter()
        .filter(|key| a.has(key))
        .count()
        > 1
    {
        return Err("Выберите один фильтр из todo, done и status".into());
    }
    let status = a
        .get("status")
        .map(|s| {
            let mut chars = s.chars();
            chars
                .next()
                .filter(|c| !c.is_control() && !matches!(c, '[' | ']') && chars.next().is_none())
                .ok_or("Нужен один символ статуса")
        })
        .transpose()?;
    let mut count = 0;
    let mut scan = |path: &str, text: &str| {
        let mut first = true;
        vault::visit_tasks(text, |number, mark, body| {
            let done = matches!(mark, 'x' | 'X');
            if line.is_some_and(|n| n != number)
                || status.is_some_and(|s| s != mark)
                || (a.has("done") && !done)
                || (a.has("todo") && done)
            {
                return Ok(());
            }
            count += 1;
            if out.total {
                return Ok(());
            }
            let row = match a.format.as_str() {
                "json" => String::new(),
                "text" if single => format!("{path}:{number}\t[{mark}] {body}"),
                "text" if a.has("verbose") => {
                    if first {
                        out.row(path, || unreachable!())?;
                        first = false;
                    }
                    format!("  {number}\t[{mark}] {body}")
                }
                "text" => format!("[{mark}] {body}"),
                format => record(
                    format,
                    &[path, &number.to_string(), &mark.to_string(), body],
                ),
            };
            let value = || json!({"path":path,"line":number,"status":mark,"done":done,"text":body});
            if single && out.json {
                out.write(&format!("{}\n", value()))
            } else {
                out.row(&row, value)
            }
        })
    };
    if let Some((path, body)) = note {
        scan(&path, &body)?;
    } else {
        reader.refresh(|| false)?;
        for path in reader.paths() {
            let (body, _) = reader.read(path).map_err(|e| format!("{path} · {e}"))?;
            scan(path, &body)?;
        }
    }
    if single {
        if count == 0 {
            return Err("В этой строке нет задачи".into());
        }
        return Ok(());
    }
    out.finish(count)
}

pub(super) fn unresolved(a: &Args, reader: &mut VaultReader, out: &mut Output<'_>) -> Result<()> {
    let mut rows = BTreeMap::new();
    let mut total = 0usize;
    reader.unresolved_local(a.has("fragments"), |path, target, count| {
        total += count;
        if !out.total {
            let source = a.has("verbose").then(|| path.to_owned());
            *rows.entry((target, source)).or_insert(0usize) += count;
        }
    })?;
    for ((name, source), count) in rows {
        let mut fields = vec![name.as_str()];
        let number = count.to_string();
        if a.has("counts") {
            fields.push(&number);
        }
        if let Some(path) = source.as_deref() {
            fields.push(path);
        }
        out.row(&record(&a.format, &fields), || {
            if source.is_none() && !a.has("counts") {
                return json!(name);
            }
            let mut item = json!({"name":name});
            if a.has("counts") {
                item["count"] = json!(count);
            }
            if let Some(path) = source.as_deref() {
                item["source"] = json!(path);
            }
            item
        })?;
    }
    out.finish(total)
}
