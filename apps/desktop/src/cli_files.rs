use super::{Args, Output, Result, VaultReader, json};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn prefix(value: Option<&str>) -> Result<String> {
    let name = value.unwrap_or("").trim_end_matches('/');
    if name.is_empty() {
        return Ok(String::new());
    }
    if name.split('/').any(|s| {
        s.is_empty()
            || s.starts_with('.')
            || s.contains(['\\', ':'])
            || s.chars().any(char::is_control)
    }) {
        return Err("Для папки нужен относительный путь через /".into());
    }
    Ok(format!("{name}/"))
}

fn timestamp(value: std::io::Result<SystemTime>) -> Option<u64> {
    value
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

fn extension(path: &str) -> &str {
    path.rsplit('/')
        .next()
        .and_then(|leaf| leaf.rsplit_once('.'))
        .map_or("", |(_, ext)| ext)
}

pub(super) fn target(a: &Args, reader: &mut VaultReader) -> Result<String> {
    match (a.get("file"), a.get("path")) {
        (Some(name), None)
            if !extension(name).is_empty() && !extension(name).eq_ignore_ascii_case("md") =>
        {
            reader.inventory()?.resolve_file(name)
        }
        (Some(_), None) => a.note_path(reader),
        (None, Some(exact)) => Ok(exact.to_owned()),
        _ => Err("Укажите file или path".into()),
    }
}

pub(super) fn run(a: &Args, r: &mut VaultReader, out: &mut Output<'_>) -> Result<()> {
    if a.cmd == "read" {
        let path = target(a, r)?;
        let text = if extension(&path).eq_ignore_ascii_case("md") {
            r.select(&path)?;
            r.read(&path)?.0
        } else {
            r.inventory()?.structured_text(&path)?
        };
        return if out.json {
            out.write(&format!("{}\n", json!({"path":path,"text":text})))
        } else {
            out.write(&text)
        };
    }
    if a.cmd == "file" {
        let path = target(a, r)?;
        let name = std::path::Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let m = r.inventory()?.metadata(&path)?;
        let created = timestamp(m.created());
        let modified = timestamp(m.modified());
        let ext = extension(&path);
        if out.json {
            out.write(&json!({"path":path,"name":name,"extension":ext,"size":m.len(),"created":created,"modified":modified}).to_string())?;
            return out.write("\n");
        }
        let time = |v: Option<u64>| v.map_or_else(|| "—".to_string(), |n| n.to_string());
        return out.write(&format!(
            "path\t{path}\nname\t{name}\nextension\t{ext}\nsize\t{}\ncreated\t{}\nmodified\t{}\n",
            m.len(),
            time(created),
            time(modified)
        ));
    }
    let vault = a.cmd == "vault";
    let folder = vault || a.cmd == "folder";
    let root = vault
        .then(|| r.local_root())
        .transpose()?
        .unwrap_or_default();
    let name = std::path::Path::new(&root)
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or(&root);
    let info = a.get("info");
    match info {
        Some(key @ ("path" | "name")) if vault => {
            let value = if key == "path" { root.as_str() } else { name };
            let text = if out.json {
                json!(value).to_string()
            } else {
                value.to_owned()
            };
            return out.write(&format!("{text}\n"));
        }
        None | Some("folders" | "files" | "notes" | "size") => (),
        _ => return Err("Неизвестный параметр info".into()),
    }
    let prefix = prefix(a.get(if folder { "path" } else { "folder" }))?;
    if a.cmd == "files" {
        let ext = a.get("ext").unwrap_or("*");
        if ext.contains(['.', '/', '\\', ':']) || (ext != "*" && ext.contains('*')) {
            return Err("Укажите расширение без точки или * для всех файлов".into());
        }
        if ext.eq_ignore_ascii_case("md") {
            r.refresh(|| false)?;
            let mut count = 0;
            for path in r.paths().filter(|p| p.starts_with(&prefix)) {
                out.row(path, || json!(path))?;
                count += 1;
            }
            return out.finish(count);
        }
        let inventory = r.inventory()?;
        let mut paths: Vec<_> = inventory
            .files(|p| {
                p.starts_with(&prefix) && (ext == "*" || extension(p).eq_ignore_ascii_case(ext))
            })
            .map(|(p, _)| p)
            .collect();
        paths.sort_unstable();
        for path in &paths {
            out.row(path, || json!(path))?;
        }
        return out.finish(paths.len());
    }
    let inventory = r.inventory()?;
    if !folder {
        let mut count = 0;
        for path in inventory
            .folders()
            .filter(|p| p.starts_with(&prefix) && **p != prefix)
        {
            let path = path.trim_end_matches('/');
            out.row(path, || json!(path))?;
            count += 1;
        }
        return out.finish(count);
    }
    let recursive = vault || a.has("recursive");
    if !prefix.is_empty() && !inventory.folders().any(|p| p == prefix) {
        return Err("Папка не найдена".into());
    }
    let include = |p: &str| {
        p.strip_prefix(&prefix).is_some_and(|tail| {
            let name = tail.trim_end_matches('/');
            !name.is_empty() && (recursive || !name.contains('/'))
        })
    };
    let folders = inventory.folders().filter(|p| include(p)).count();
    let mut files = 0usize;
    let mut notes = 0usize;
    let mut size = 0u64;
    for (p, meta) in inventory.files(include) {
        files += 1;
        notes += usize::from(extension(p).eq_ignore_ascii_case("md"));
        size = size
            .checked_add(meta.len())
            .ok_or("Слишком большой объём файлов")?;
    }
    if let Some(field) = info {
        let count = match field {
            "files" => files.to_string(),
            "folders" => folders.to_string(),
            "notes" => notes.to_string(),
            _ => size.to_string(),
        };
        return out.write(&format!("{count}\n"));
    }
    if vault {
        let summary = if out.json {
            json!({"name":name,"path":root,"folders":folders,"files":files,"notes":notes,"size":size}).to_string()
        } else {
            format!(
                "name\t{name}\npath\t{root}\nfolders\t{folders}\nfiles\t{files}\nnotes\t{notes}\nsize\t{size}"
            )
        };
        return out.write(&format!("{summary}\n"));
    }
    let path = prefix.trim_end_matches('/');
    if out.json {
        out.write(&json!({"path":path,"recursive":recursive,"folders":folders,"files":files,"notes":notes,"size":size}).to_string())?;
        out.write("\n")
    } else {
        out.write(&format!("path\t{path}\nrecursive\t{recursive}\nfolders\t{folders}\nfiles\t{files}\nnotes\t{notes}\nsize\t{size}\n"))
    }
}
