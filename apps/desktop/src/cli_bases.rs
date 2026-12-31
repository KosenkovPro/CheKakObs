use super::{Args, Output, Result, VaultReader, json};
use vault::bases::CsvSeparator;

fn number(a: &Args, key: &str) -> Result<Option<usize>> {
    a.get(key)
        .map(|s| {
            s.parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| format!("{key} должен быть положительным целым числом"))
        })
        .transpose()
}

pub(super) fn run(a: &Args, reader: &VaultReader, out: &mut Output<'_>) -> Result<()> {
    let catalog = reader.base_catalog()?;
    if a.cmd == "bases" {
        let prefix = super::cli_files::prefix(a.get("folder"))?;
        let mut count = 0;
        for path in catalog.paths().filter(|p| p.starts_with(&prefix)) {
            out.row(path, || json!(path))?;
            count += 1;
        }
        return out.finish(count);
    }
    let path = catalog.resolve(a.get("file"), a.get("path"))?;
    if a.cmd == "base:views" {
        let views = catalog.view_details(&path)?;
        for (i, info) in views.iter().enumerate() {
            let (name, kind) = (&info.name, &info.kind);
            let index = i + 1;
            let supported = matches!(kind.as_deref(), Some("table" | "cards" | "list"));
            let label = |s: &Option<String>| {
                s.as_deref()
                    .unwrap_or("—")
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect::<String>()
            };
            out.row(
                &format!("{index}\t{}\t{}", label(kind), label(name)),
                || {
                    json!({
                        "index":index,"name":name,"type":kind,"kindSupported":supported,"viewIssue":info.issue
                    })
                },
            )?;
        }
        return out.finish(views.len());
    }
    let name = a.get("view");
    let index = number(a, "index")?;
    if index.is_some() && name.is_some() {
        return Err("Выберите view или index".into());
    }
    let limit = number(a, "limit")?;
    if out.total && (limit.is_some() || a.has("separator")) {
        return Err("Для total не нужны limit и separator".into());
    }
    let separator = match a.get("separator") {
        Some(_) if a.format != "csv" => {
            return Err("Параметр separator доступен только для CSV".into());
        }
        None | Some("comma") => CsvSeparator::Comma,
        Some("semicolon") => CsvSeparator::Semicolon,
        _ => return Err("Выберите comma или semicolon".into()),
    };
    let (selected, doc) = catalog.query(&path, index.unwrap_or(1) - 1, name)?;
    let table = doc.table.as_ref().map_err(Clone::clone)?;
    let total = table.rows.len();
    let count = total.min(limit.unwrap_or(total));
    if table.skipped != 0 || table.incomplete_yaml != 0 || table.incomplete_backlinks != 0 {
        eprintln!(
            "ckobs · Неполные данные. Пропущено строк {}, ошибки YAML {}, неполные обратные ссылки {}",
            table.skipped, table.incomplete_yaml, table.incomplete_backlinks
        );
    }
    if out.total {
        return out.finish(total);
    }
    let indices = (count < total).then(|| (0..count).collect::<Vec<_>>());
    match a.format.as_str() {
        "csv" => out.write(
            table
                .csv_export_with_separator(indices.as_deref(), None, separator)?
                .as_str(),
        ),
        "md" | "tsv" => {
            let value = match indices {
                Some(ids) => table.clipboard_results(&ids, a.format == "md")?,
                None if a.format == "md" => table.clipboard_markdown()?,
                None => table.clipboard_tsv()?,
            };
            out.write(&value)?;
            out.write("\n")
        }
        "paths" => {
            for row in table.rows.iter().take(count) {
                out.write(&row.path)?;
                out.write("\n")?;
            }
            Ok(())
        }
        "json" => {
            // Keep duplicate headings and deliberately empty cells. Stream rows
            // rather than collecting a second copy of the full rendered table.
            let meta = json!({
                "path":path,"revision":doc.file_revision(),"index":selected+1,
                "view":doc.views.get(selected),"type":doc.view_kind(selected),
                "headers":table.headers,"keys":(0..table.headers.len()).map(|i|table.column_key(i)).collect::<Vec<_>>(),
                "total":total,"count":count,"skipped":table.skipped,
                "incompleteYaml":table.incomplete_yaml,"incompleteBacklinks":table.incomplete_backlinks
            });
            out.write("{\"base\":")?;
            out.write(&meta.to_string())?;
            out.write(",\"rows\":[")?;
            for (i, row) in table.rows.iter().take(count).enumerate() {
                if i != 0 {
                    out.write(",")?;
                }
                out.write(
                    &json!({"path":row.path,"group":row.group,"cells":row.cells}).to_string(),
                )?;
            }
            out.write("]}\n")
        }
        _ => Err("Неизвестный формат выгрузки базы".into()),
    }
}
