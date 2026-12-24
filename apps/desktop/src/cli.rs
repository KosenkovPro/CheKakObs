mod cli_inventory;
mod cli_properties;
mod mcp_config;
mod updates;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};
use vault::{
    Counts, NoteQuery, VaultReader,
    tags::{Catalog, NoteTags},
};

const HELP: &str = r#"ckobs --vault <абсолютный путь> <команда> [параметры] [format=json]
  mcp:config       вывести JSON для MCP-клиента без запуска сервера
  files            [folder=папка] [ext=md] [total]
  read             file=имя | path=путь.md
  outline          file=имя | path=путь.md [format=tree|md|json] [total]
  links, backlinks file=имя | path=путь.md [counts] [total]
  tasks            [file=имя | path=путь.md] [todo | done | status=символ] [verbose] [total] [format=text|json|tsv|csv]
  task             ref=путь.md:строка | (file=имя | path=путь.md) line=N [format=text|json|tsv|csv]
  unresolved       [counts] [verbose] [total] [format=tsv|json|csv]
  orphans, deadends [total]
  wordcount        file=имя | path=путь.md [words] [characters]
  properties       [file=имя | path=путь.md] [name=ключ] [sort=count] [counts] [total] [format=yaml|json|tsv]
  property:read    name=ключ file=имя | path=путь.md [format=text|json|yaml]
  tags             [file=имя | path=путь.md] [sort=count] [counts] [total]
  search           query=запрос [path=папка] [case] [limit=N] [total]
  search:context   query=запрос [path=папка] [case] [limit=N]
Только чтение Markdown. Укажите относительные пути через /.
Без открытия хранилища:
  ckobs --version
  ckobs update:check [preview] [verify=путь]  (запрос к GitHub)
  ckobs extension:check <пакет.json>
  ckobs plugin:inspect <manifest.json>"#;
type Result<T> = std::result::Result<T, String>;
struct Args {
    cmd: String,
    params: BTreeMap<String, String>,
    format: String,
}
impl Args {
    fn parse(cmd: String, args: impl Iterator<Item = String>) -> Result<Self> {
        let (values, flags, formats) = match cmd.as_str() {
            "files" => ("folder ext", "total", "text json"),
            "read" => ("file path", "", "text json"),
            "outline" => ("file path", "total", "tree md json"),
            "tasks" => (
                "file path status",
                "todo done verbose total",
                "text json tsv csv",
            ),
            "task" => ("ref file path line", "", "text json tsv csv"),
            "unresolved" => ("", "counts verbose total", "tsv json csv"),
            "orphans" | "deadends" => ("", "total", "text json"),
            "links" | "backlinks" => ("file path", "counts total", "tsv json"),
            "wordcount" => ("file path", "words characters", "text json"),
            "properties" => ("file path name sort", "counts total", "yaml json tsv"),
            "property:read" => ("file path name", "", "text json yaml"),
            "tags" => ("file path sort", "counts total", "tsv json"),
            "search" => ("query path limit", "case total", "text json"),
            "search:context" => ("query path limit", "case", "text json"),
            _ => return Err("Неизвестная команда. Справка — ckobs --help".into()),
        };
        let mut params = BTreeMap::new();
        for arg in args {
            let (key, value) = match arg.split_once('=') {
                Some((k, v))
                    if !v.is_empty()
                        && (k == "format" || values.split_whitespace().any(|name| name == k)) =>
                {
                    (k, v)
                }
                None if flags.split_whitespace().any(|name| name == arg) => (arg.as_str(), ""),
                _ => return Err(format!("Неверный параметр команды {cmd}")),
            };
            if params.insert(key.to_owned(), value.to_owned()).is_some() {
                return Err(format!("Повторный параметр {key}"));
            }
        }
        let format = params
            .remove("format")
            .unwrap_or_else(|| formats.split_whitespace().next().unwrap().into());
        if !formats.split_whitespace().any(|s| s == format) {
            return Err("Неизвестный формат вывода".into());
        }
        Ok(Self {
            cmd,
            params,
            format,
        })
    }
    fn get(&self, key: &str) -> Option<&str> {
        self.params.get(key).map(String::as_str)
    }
    fn has(&self, key: &str) -> bool {
        self.params.contains_key(key)
    }
    fn note(&self, r: &mut VaultReader) -> Result<(String, String)> {
        let path = match (self.get("file"), self.get("path")) {
            (Some(name), None) => {
                r.refresh(|| false)?;
                r.resolve_note(name)?
            }
            (None, Some(path)) => {
                r.select(path)?;
                path.to_owned()
            }
            _ => return Err("Нужен один параметр file или path".into()),
        };
        let (body, _) = r.read(&path)?;
        Ok((path, body))
    }
}
struct Output<'a> {
    stream: &'a mut dyn Write,
    json: bool,
    total: bool,
    first: bool,
}
impl Output<'_> {
    fn write(&mut self, s: &str) -> Result<()> {
        self.stream
            .write_all(s.as_bytes())
            .map_err(|e| e.to_string())
    }
    fn row(&mut self, text: &str, value: impl FnOnce() -> Value) -> Result<()> {
        if self.total {
            return Ok(());
        }
        if self.json {
            self.write(if self.first { "[" } else { "," })?;
            self.first = false;
            self.write(&value().to_string())
        } else {
            self.write(text)?;
            self.write("\n")
        }
    }
    fn finish(&mut self, count: usize) -> Result<()> {
        if self.total {
            self.write(&format!("{count}\n"))
        } else if self.json {
            self.write(if self.first { "[]\n" } else { "]\n" })
        } else {
            Ok(())
        }
    }
    fn label(&mut self, key: &str, count: usize, counts: bool) -> Result<()> {
        if counts {
            self.row(
                &format!("{key}\t{count}"),
                || json!({"name":key,"count":count}),
            )
        } else {
            self.row(key, || json!(key))
        }
    }
}

fn scan(a: &Args, r: &mut VaultReader, out: &mut Output<'_>) -> Result<()> {
    let files = a.cmd == "files";
    let context = a.cmd == "search:context";
    let query = if files {
        None
    } else {
        Some(NoteQuery::parse(
            a.get("query").ok_or("Укажите query")?,
            a.has("case"),
        )?)
    };
    let limit = a
        .get("limit")
        .map(str::parse::<usize>)
        .transpose()
        .map_err(|_| "Неверный limit")?
        .unwrap_or(usize::MAX);
    let folder = a
        .get(if files { "folder" } else { "path" })
        .unwrap_or("")
        .trim_end_matches('/');
    if !folder.is_empty()
        && folder
            .split('/')
            .any(|p| p.is_empty() || p.starts_with('.') || p.contains('\\'))
    {
        return Err("Укажите относительную папку через /".into());
    }
    let prefix = if folder.is_empty() {
        String::new()
    } else {
        format!("{folder}/")
    };
    let mut matched = 0;
    let mut count = 0;
    r.refresh(|| false)?;
    for path in r.paths() {
        if matched >= limit {
            break;
        }
        if !path.starts_with(&prefix)
            || a.get("ext").is_some_and(|ext| {
                !path
                    .rsplit_once('.')
                    .is_some_and(|(_, e)| e.eq_ignore_ascii_case(ext))
            })
        {
            continue;
        }
        let Some(q) = &query else {
            count += 1;
            out.row(path, || json!(path))?;
            continue;
        };
        if !q.possible(path) {
            continue;
        }
        let (text, _) = r.read(path).map_err(|e| format!("{path} · {e}"))?;
        let Some((hits, rows)) = q.matches(path, &text, context)? else {
            continue;
        };
        matched += 1;
        count += hits;
        if !context {
            out.row(path, || json!(path))?;
            continue;
        }
        if rows.is_empty() {
            out.row(path, || json!({"path":path,"line":null,"text":null}))?;
            continue;
        }
        let mut lines = text.split('\n');
        let mut prev = 0;
        for line in rows {
            let s = lines.nth(line - prev - 1).ok_or("Строка вне заметки")?;
            prev = line;
            out.row(
                &format!("{path}:{line}: {s}"),
                || json!({"path":path,"line":line,"text":s}),
            )?;
        }
    }
    out.finish(count)
}

fn execute(a: &Args, r: &mut VaultReader, out: &mut Output<'_>) -> Result<()> {
    match a.cmd.as_str() {
        "search" | "search:context" | "files" => return scan(a, r, out),
        "task" | "tasks" => return cli_inventory::tasks(a, r, out),
        "unresolved" => return cli_inventory::unresolved(a, r, out),
        "backlinks" | "orphans" | "deadends" => {
            let target = if a.cmd == "backlinks" {
                Some(a.note(r)?.0)
            } else {
                None
            };
            r.refresh(|| false)?;
            let mut candidates = std::collections::BTreeSet::new();
            if a.cmd == "orphans" {
                candidates.extend(r.paths().map(String::from));
            }
            let mut count = 0;
            for source in r.paths() {
                let targets = r
                    .note_links(source)
                    .map_err(|e| format!("{source} · {e}"))?;
                if let Some(path) = &target {
                    if let Some(&hits) = targets.get(path) {
                        out.label(source, hits, a.has("counts"))?;
                        count += hits;
                    }
                } else if a.cmd == "deadends" {
                    if targets.is_empty() {
                        out.row(source, || json!(source))?;
                        count += 1;
                    }
                } else {
                    for path in targets.keys() {
                        candidates.remove(path);
                    }
                }
            }
            for path in candidates {
                out.row(&path, || json!(path))?;
                count += 1;
            }
            return out.finish(count);
        }
        "properties" | "property:read" => return cli_properties::execute(a, r, out),
        "tags" => {
            let mut catalog = Catalog::default();
            let frequency = match a.get("sort") {
                None | Some("name") => false,
                Some("count") => true,
                _ => return Err("Нужен sort=name или sort=count".into()),
            };
            if a.has("path") || a.has("file") {
                let (path, text) = a.note(r)?;
                catalog.update(&path, NoteTags::parse(&text));
            } else {
                r.refresh(|| false)?;
                for path in r.paths() {
                    let (text, _) = r.read(path).map_err(|e| format!("{path} · {e}"))?;
                    catalog.update(path, NoteTags::parse(&text));
                }
            }
            let rows = catalog.rows(false, frequency, &Default::default());
            for row in &rows {
                out.label(&row.name, row.count, a.has("counts"))?
            }
            return out.finish(rows.len());
        }
        _ => (),
    }
    let (path, text) = a.note(r)?;
    match a.cmd.as_str() {
        "read" if out.json => out.write(&format!("{}\n", json!({"path":path,"text":text}))),
        "read" => out.write(&text),
        "outline" => {
            let headings = vault::outline(&text);
            for h in &headings {
                let label = if a.format == "md" {
                    format!("{} {}", "#".repeat(h.level), h.title)
                } else {
                    format!("{}{}", "  ".repeat(h.depth), h.title)
                };
                out.row(
                    &label,
                    || json!({"title":h.title,"line":h.row+1,"level":h.level}),
                )?;
            }
            out.finish(headings.len())
        }
        "links" => {
            let links = vault::outgoing(&text);
            for link in &links {
                out.label(&link.target, link.count, a.has("counts"))?
            }
            out.finish(links.len())
        }
        "wordcount" => {
            let c = Counts::note(&text);
            let result = match (a.has("words"), a.has("characters")) {
                (true, false) => c.words.to_string(),
                (false, true) => c.utf16.to_string(),
                _ if out.json => json!({"words":c.words,"characters":c.utf16}).to_string(),
                _ => format!("words\t{}\ncharacters\t{}", c.words, c.utf16),
            };
            out.write(&format!("{result}\n"))
        }
        _ => unreachable!(),
    }
}
fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.is_none()
        || first
            .as_deref()
            .is_some_and(|v| v == "--help" || v == "-h" || v == "help")
    {
        return writeln!(io::stdout().lock(), "{HELP}").map_err(|e| e.to_string());
    }
    let first = first.unwrap();
    if first == "--version" && args.len() == 0 {
        return writeln!(io::stdout().lock(), "ckobs {}", env!("CARGO_PKG_VERSION"))
            .map_err(|e| e.to_string());
    }
    if first == "update:check" {
        let mut preview = false;
        let mut verify = None;
        for arg in args {
            if arg == "preview" && !preview {
                preview = true;
            } else if let Some(path) = arg
                .to_str()
                .and_then(|s| s.strip_prefix("verify="))
                .filter(|s| !s.is_empty() && verify.is_none())
            {
                verify = Some(path.to_owned());
            } else {
                return Err("Использование — ckobs update:check [preview] [verify=путь]".into());
            }
        }
        let report = updates::check(preview)?;
        let verified_asset = if let Some(path) = verify.as_deref() {
            let path = Path::new(path);
            let (release, asset) = report.asset_for(path)?;
            asset.verify(path)?;
            Some((release, asset))
        } else {
            None
        };
        let package = |a: &updates::Asset| {
            json!({
                "name":a.name, "bytes":a.size, "sha256":a.digest,
                "target":a.target, "compatible":a.compatible()
            })
        };
        let platform = report.platform_update();
        let result = json!({
            "verified":verified_asset.map(|_|true),
            "verifiedRelease":verified_asset.map(|(release,_)|&release.tag),
            "verifiedCompatible":verified_asset.and_then(|(_,asset)|asset.compatible()),
            "platformUpdate":platform.map(|r|json!({
                "tag":r.tag, "preview":r.preview, "url":r.url(),
                "assets":r.matching().map(package).collect::<Vec<_>>(),
                "recommended":r.recommended().map(|a|&a.name)
            })),
            "target":updates::TARGET,
            "recommended":report.latest.as_ref().filter(|r|r.newer()).and_then(|r|r.recommended()).map(|a|&a.name),
            "matchingAssets":report.latest.as_ref().map(|r|r.matching().count()),
            "current":updates::CURRENT,
            "latest":report.latest.as_ref().map(|r|&r.tag),
            "available":report.latest.as_ref().map(updates::Release::newer),
            "url":report.url(),"status":report.status(),"limited":report.limited,
            "assets":report.latest.as_ref().map(|release|release.assets.iter().map(package).collect::<Vec<_>>())
        });
        return writeln!(io::stdout().lock(), "{result}").map_err(|e| e.to_string());
    }
    if first == "extension:check" || first == "plugin:inspect" {
        let file = args.next().ok_or("Укажите файл JSON")?;
        if args.next().is_some() {
            return Err("Укажите ровно один файл JSON".into());
        }
        let result = if first == "extension:check" {
            let package = vault::extensions::Package::load(Path::new(&file))?;
            json!({"valid":true,"package":package})
        } else {
            let manifest = vault::extensions::Manifest::inspect(Path::new(&file))?;
            json!({"manifest":manifest,"warnings":manifest.warnings(),"executable":false})
        };
        return writeln!(io::stdout().lock(), "{result}").map_err(|e| e.to_string());
    }
    if first != "--vault" {
        return Err("Укажите --vault и абсолютный путь к папке".into());
    }
    let root = args.next().ok_or("Нет папки")?;
    let args = args
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "Неверная кодировка аргумента")
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if args.first().is_some_and(|s| s == "mcp:config") {
        if args.len() != 1 {
            return Err("Использование — ckobs --vault <папка> mcp:config".into());
        }
        let config = mcp_config::for_folder(Path::new(&root))?;
        return writeln!(io::stdout().lock(), "{config}").map_err(|e| e.to_string());
    }
    let mut args = args.into_iter();
    let a = Args::parse(args.next().ok_or("Нет команды")?, args)?;
    let mut reader = VaultReader::open(Path::new(&root))?;
    let mut stream = io::BufWriter::new(io::stdout().lock());
    let mut out = Output {
        stream: &mut stream,
        json: a.format == "json",
        total: a.has("total"),
        first: true,
    };
    execute(&a, &mut reader, &mut out)?;
    stream.flush().map_err(|e| e.to_string())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ckobs · {e}");
            ExitCode::FAILURE
        }
    }
}
