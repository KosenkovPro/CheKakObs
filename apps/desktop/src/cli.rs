mod cli_bases;
mod cli_bookmarks;
mod cli_capture;
mod cli_files;
mod cli_history;
mod cli_inventory;
mod cli_journal;
mod cli_move;
mod cli_open;
mod cli_properties;
mod mcp_config;
mod sync_server;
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
  mcp:config       JSON для чтения без запуска сервера
  mcp:config --desktop   JSON для управления отдельным окном с правами пользователя
                         (запись файлов, буфер обмена, внешние приложения)
  open             [file=имя | path=документ | daily [date=ГГГГ-ММ-ДД]] [newtab | paneType=tab|split|window]
  random           [folder=папка] [newtab | paneType=tab|split|window]
  search:open      query=запрос [case]
  uri              (file=имя | path=документ | daily [date=ГГГГ-ММ-ДД]) [obsidian] [paneType=tab|split|window]
  search:uri       query=запрос [case] [obsidian]
                   Для open и uri можно задать fragment=заголовок, ^блок,
                   page=номер, t=секунды или имя представления Bases без начального #.
                   open, random и search:open запускают CheKakObs из папки ckobs.
                   uri и search:uri только печатают ссылку.
  random:path      [folder=папка] путь случайной заметки
  random:read      [folder=папка] содержимое случайной заметки
  daily:path       [date=ГГГГ-ММ-ДД]
  daily:read       [date=ГГГГ-ММ-ДД]
  unique           [confirm=токен]  создать уникальную заметку по шаблону
  daily            [date=ГГГГ-ММ-ДД] [confirm=токен]  создать по шаблону
  daily:append, daily:prepend [date=ГГГГ-ММ-ДД] (content=текст | stdin)
                   [heading=раздел] [spacing=newline|inline|auto] [confirm=токен]
  templates        [total]
  template:read    path=шаблон.md [target=заметка.md для подстановки переменных]
  template:insert  template=путь_шаблона.md (file=имя | path=путь.md) [prepend]
                   [heading=раздел] [spacing=newline|inline|auto] [confirm=токен]
  files            [folder=папка] [ext=md | ext=pdf | ext=*] [total]
  file             file=заметка | path=путь_файла
  move             (file=заметка | path=путь) to=новый_путь [links=update|skip] [confirm=код]
  rename           (file=заметка | path=путь) name=новое_имя [links=update|skip] [confirm=код]
  delete           (file=заметка | path=путь.md) [confirm=код]  в корзину CheKakObs
  move:undo        [confirm=код]  отменить последний перенос или переименование
  folders          [folder=папка] [total]
  folder           [path=папка] [recursive]
  bookmarks        [type=file|folder|group|search|link|heading|block|graph] [query=текст]
                   [total] [format=tree|json|tsv]  закладки и группы CheKakObs
  bases            [folder=папка] [total] [format=text|json]
  base:views       (file=имя | path=путь.base) [total] [format=text|json]
  base:query       (file=имя | path=путь.base) [view=имя | index=N с единицы]
                   [total | limit=N] [format=json|csv|tsv|md|paths]
                   [separator=comma|semicolon только для CSV]
  trash            [query=имя] [total]  записи корзины CheKakObs
  history:paths    [query=имя] [total]  пути заметок в локальном архиве
  history          (file=имя | path=путь.md) [total]  версии от новых к старым
  history:read     (file=имя | path=путь.md) version=N с единицы
  history:diff     (file=имя | path=путь.md) version=N [against=M вместо файла на диске]
  history:restore  (file=имя | path=путь.md) version=N to=новый.md [confirm=токен]
  read             file=имя | path=путь.md
  outline          file=имя | path=путь.md [format=tree|md|json] [total]
  links, backlinks file=имя | path=путь.md [counts] [total]
  tasks            [file=имя | path=путь.md | daily [date=ГГГГ-ММ-ДД]] [todo | done | status=символ] [verbose] [total] [format=text|json|tsv|csv]
  task             ref=путь.md:строка | (file=имя | path=путь.md | daily [date=ГГГГ-ММ-ДД]) line=N [format=text|json|tsv|csv]
                   [toggle | done | todo | status=символ] [confirm=токен]
  unresolved       [counts] [verbose] [fragments] [total] [format=tsv|json|csv]
  orphans, deadends [total]
  wordcount        file=имя | path=путь.md [words] [characters]
  properties       [file=имя | path=путь.md] [name=ключ] [sort=count] [counts] [total] [format=yaml|json|tsv]
  property:read    name=ключ file=имя | path=путь.md [format=text|json|yaml]
  property:set     name=ключ (file=имя | path=путь.md) value=значение [type=тип]
  property:append  name=ключ (file=имя | path=путь.md) value=элемент
  property:remove  name=ключ (file=имя | path=путь.md) [index=N с единицы]
  property:rename  name=ключ (file=имя | path=путь.md) to=новый_ключ
  property:convert name=ключ (file=имя | path=путь.md) type=тип
                   text, number, date, datetime, checkbox, list (JSON-массив строк)
                   Для записи свойства повторите команду с confirm=токен
  aliases          [file=имя | path=путь.md] [verbose] [total]
  tag              name=метка [nested] [files] [total]
  tags             [file=имя | path=путь.md] [sort=count] [counts] [total]
  search           query=запрос [path=папка] [case] [limit=N] [total]
  search:context   query=запрос [path=папка] [case] [limit=N]
  create           path=путь.md [content=текст | stdin] [confirm=токен]
  append, prepend  (file=имя | path=путь.md) (content=текст | stdin)
                   [heading=раздел] [spacing=newline|inline|auto] [confirm=токен]
Вместо file или path можно указать daily [date=ГГГГ-ММ-ДД] для file, read, outline,
links, backlinks, task, tasks, wordcount, properties, property:*, aliases и tags.
Пути относительно хранилища через /. Запись Markdown только с confirm из предпросмотра.
Без открытия хранилища:
  ckobs --version
  ckobs publish:init <новая папка сайта>
  ckobs publish:serve <папка сайта> <сертификат.pem> <ключ.pem> [IP:порт]
  ckobs sync:key   создать случайный ключ шифрования содержимого
  ckobs sync:init <новая папка базы>
  ckobs sync:serve <папка базы> <сертификат.pem> <ключ.pem> [IP:порт]
  ckobs sync:backup <папка базы> <новая папка копии>
  ckobs sync:history <папка базы> <путь файла> [до номера версии]
  ckobs sync:restore <папка базы> <путь файла> <версия> <текущая версия>
  ckobs install:check [format=json|text]  (локальный комплект Windows x64)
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
            "open" => ("file path paneType fragment", "newtab", "text json"),
            "random" => ("folder paneType", "newtab", "text json"),
            "search:open" => ("query", "case", "text json"),
            "uri" => ("file path paneType fragment", "obsidian", "text json"),
            "search:uri" => ("query", "case obsidian", "text json"),
            "random:path" | "random:read" => ("folder", "", "text json"),
            "unique" => ("confirm", "", "text json"),
            "daily" => ("date confirm", "", "text json"),
            "daily:path" | "daily:read" => ("date", "", "text json"),
            "daily:append" | "daily:prepend" => {
                ("date content heading spacing confirm", "stdin", "text json")
            }
            "templates" => ("", "total", "text json"),
            "template:read" => ("path target", "", "text json"),
            "template:insert" => (
                "template file path heading spacing confirm",
                "prepend",
                "text json",
            ),
            "create" => ("path content confirm", "stdin", "text json"),
            "append" | "prepend" => (
                "file path content heading spacing confirm",
                "stdin",
                "text json",
            ),
            "files" => ("folder ext", "total", "text json"),
            "file" => ("file path", "", "text json"),
            "move" => ("file path to links confirm", "", "text json"),
            "rename" => ("file path name links confirm", "", "text json"),
            "move:undo" => ("confirm", "", "text json"),
            "delete" => ("file path confirm", "", "text json"),
            "folders" => ("folder", "total", "text json"),
            "folder" => ("path", "recursive", "text json"),
            "bases" => ("folder", "total", "text json"),
            "base:views" => ("file path", "total", "text json"),
            "base:query" => (
                "file path view index limit separator",
                "total",
                "json csv tsv md paths",
            ),
            "bookmarks" => ("type query", "total", "tree json tsv"),
            "trash" | "history:paths" => ("query", "total", "text json"),
            "history" => ("file path", "total", "text json"),
            "history:read" => ("file path version", "", "text json"),
            "history:diff" => ("file path version against", "", "text json"),
            "history:restore" => ("file path version to confirm", "", "text json"),
            "read" => ("file path", "", "text json"),
            "outline" => ("file path", "total", "tree md json"),
            "tasks" => (
                "file path status",
                "todo done verbose total",
                "text json tsv csv",
            ),
            "task" => (
                "ref file path line status confirm",
                "toggle done todo",
                "text json tsv csv",
            ),
            "unresolved" => ("", "counts verbose fragments total", "tsv json csv"),
            "orphans" | "deadends" => ("", "total", "text json"),
            "links" | "backlinks" => ("file path", "counts total", "tsv json"),
            "wordcount" => ("file path", "words characters", "text json"),
            "properties" => ("file path name sort", "counts total", "yaml json tsv"),
            "property:read" => ("file path name", "", "text json yaml"),
            "property:set" => ("file path name value type confirm", "", "text json"),
            "property:append" => ("file path name value confirm", "", "text json"),
            "property:remove" => ("file path name index confirm", "", "text json"),
            "property:rename" => ("file path name to confirm", "", "text json"),
            "property:convert" => ("file path name type confirm", "", "text json"),
            "aliases" => ("file path", "verbose total", "tsv json"),
            "tag" => ("name", "nested files total", "text json"),
            "tags" => ("file path sort", "counts total", "tsv json"),
            "search" => ("query path limit", "case total", "text json"),
            "search:context" => ("query path limit", "case", "text json"),
            _ => return Err("Неизвестная команда. Справка — ckobs --help".into()),
        };
        let journal_target = matches!(
            cmd.as_str(),
            "open"
                | "uri"
                | "file"
                | "read"
                | "outline"
                | "links"
                | "backlinks"
                | "task"
                | "tasks"
                | "wordcount"
                | "properties"
                | "aliases"
                | "tags"
                | "history"
                | "history:read"
                | "history:restore"
                | "history:diff"
        ) || cmd.starts_with("property:");
        let mut params = BTreeMap::new();
        for arg in args {
            let (key, value) = match arg.split_once('=') {
                Some((k, v))
                    if (!v.is_empty() || (cmd == "property:set" && k == "value"))
                        && (k == "format"
                            || (journal_target && k == "date")
                            || values.split_whitespace().any(|name| name == k)) =>
                {
                    (k, v)
                }
                None if (journal_target && arg == "daily")
                    || flags.split_whitespace().any(|name| name == arg) =>
                {
                    (arg.as_str(), "")
                }
                _ => return Err(format!("Неверный параметр команды {cmd}")),
            };
            if params.insert(key.to_owned(), value.to_owned()).is_some() {
                return Err(format!("Повторный параметр {key}"));
            }
        }
        if journal_target {
            if params.contains_key("date") && !params.contains_key("daily") {
                return Err("Для выбора даты добавьте параметр daily".into());
            }
            if params.contains_key("daily")
                && ["file", "path", "ref"]
                    .iter()
                    .any(|k| params.contains_key(*k))
            {
                return Err("Параметр daily уже задаёт заметку".into());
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
    fn note_path(&self, r: &mut VaultReader) -> Result<String> {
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
        Ok(path)
    }
    fn note(&self, r: &mut VaultReader) -> Result<(String, String)> {
        let path = self.note_path(r)?;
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
    let context = a.cmd == "search:context";
    let q = NoteQuery::parse(a.get("query").ok_or("Укажите query")?, a.has("case"))?;
    let limit = a
        .get("limit")
        .map(str::parse::<usize>)
        .transpose()
        .map_err(|_| "Неверный limit")?
        .unwrap_or(usize::MAX);
    let prefix = cli_files::prefix(a.get("path"))?;
    let mut matched = 0;
    let mut count = 0;
    r.refresh(|| false)?;
    for path in r.paths() {
        if matched >= limit {
            break;
        }
        if !path.starts_with(&prefix) || !q.possible(path) {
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
        "bookmarks" => return cli_bookmarks::run(a, r, out),
        "search" | "search:context" => return scan(a, r, out),
        "file" | "files" | "folder" | "folders" => return cli_files::run(a, r, out),
        "bases" | "base:views" | "base:query" => return cli_bases::run(a, r, out),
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
        "aliases" => {
            let mut count = 0;
            let mut emit = |path: &str, text: &str| -> Result<()> {
                for alias in vault::properties::aliases(text) {
                    if a.has("verbose") {
                        out.row(
                            &format!("{alias}\t{path}"),
                            || json!({"alias":alias,"path":path}),
                        )?;
                    } else {
                        out.row(&alias, || json!(alias))?;
                    }
                    count += 1;
                }
                Ok(())
            };
            if a.has("file") || a.has("path") {
                let (path, text) = a.note(r)?;
                emit(&path, &text)?;
            } else {
                r.refresh(|| false)?;
                for path in r.paths() {
                    let (text, _) = r.read(path).map_err(|e| format!("{path} · {e}"))?;
                    emit(path, &text)?;
                }
            }
            return out.finish(count);
        }
        "tag" => {
            let name = a
                .get("name")
                .and_then(|v| vault::tags::property_tag("tags", v))
                .ok_or("Укажите допустимую метку name")?;
            r.refresh(|| false)?;
            let mut count = 0;
            for path in r.paths() {
                let (text, _) = r.read(path).map_err(|e| format!("{path} · {e}"))?;
                if NoteTags::parse(&text).contains(name, a.has("nested")) {
                    if a.has("files") {
                        out.row(path, || json!(path))?;
                    }
                    count += 1;
                }
            }
            if out.total || a.has("files") {
                return out.finish(count);
            }
            let summary = if out.json {
                json!({"name":name,"count":count,"nested":a.has("nested")}).to_string()
            } else {
                format!("#{name}\t{count}")
            };
            return out.write(&format!("{summary}\n"));
        }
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
    if let Some(cmd) = first
        .to_str()
        .filter(|cmd| cmd.starts_with("sync:") || cmd.starts_with("publish:"))
    {
        return sync_server::run(cmd, args.collect());
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if first == "install:check" {
        let format = args.next();
        let text = match format.as_deref().map(|arg| arg.to_str()) {
            None | Some(Some("format=json")) => false,
            Some(Some("format=text")) => true,
            _ => return Err("Использование — ckobs install:check [format=json|text]".into()),
        };
        if args.next().is_some() {
            return Err("Лишний аргумент install:check".into());
        }
        let report = updates::installation::inspect();
        let output = if text {
            report.summary(vault::UiLanguage::default())
        } else {
            report.state().to_string()
        };
        writeln!(io::stdout().lock(), "{output}").map_err(|e| e.to_string())?;
        if !report.problems.is_empty() || !report.missing.is_empty() {
            return Err("Проверьте состав комплекта Windows и системные библиотеки".into());
        }
        return Ok(());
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
        let config = match &args[1..] {
            [] => mcp_config::for_folder(Path::new(&root))?,
            [flag] if flag == "--desktop" => mcp_config::for_window(Path::new(&root))?,
            _ => return Err("Использование — ckobs --vault <папка> mcp:config [--desktop]".into()),
        };
        return writeln!(io::stdout().lock(), "{config}").map_err(|e| e.to_string());
    }
    let mut args = args.into_iter();
    let mut a = Args::parse(args.next().ok_or("Нет команды")?, args)?;
    let mut reader = VaultReader::open(Path::new(&root))?;
    if a.has("daily") {
        // Resolve once per invocation, before a list command can fall back to
        // the whole vault. Write confirmations bind the exact resolved path.
        let path = reader.daily_path(a.get("date"))?;
        a.params.insert("path".into(), path);
    }
    if matches!(
        a.cmd.as_str(),
        "open" | "random" | "search:open" | "uri" | "search:uri"
    ) {
        return cli_open::run(Path::new(&root), &a, &mut reader);
    }
    if matches!(
        a.cmd.as_str(),
        "daily" | "unique" | "templates" | "template:read" | "random:path" | "random:read"
    ) || a.cmd.starts_with("daily:")
    {
        return cli_journal::run(Path::new(&root), &a, &mut reader);
    }
    if a.cmd.starts_with("property:") && a.cmd != "property:read" {
        return cli_properties::write_property(&a, &mut reader);
    }
    if a.cmd == "task"
        && ["toggle", "done", "todo", "status", "confirm"]
            .iter()
            .any(|k| a.has(k))
    {
        return cli_capture::task(Path::new(&root), &a, &mut reader);
    }
    if matches!(
        a.cmd.as_str(),
        "create" | "append" | "prepend" | "template:insert"
    ) {
        return cli_capture::run(Path::new(&root), &a, &mut reader);
    }
    let mut stream = io::BufWriter::new(io::stdout().lock());
    let mut out = Output {
        stream: &mut stream,
        json: a.format == "json",
        total: a.has("total"),
        first: true,
    };
    if a.cmd == "delete" {
        cli_history::recycle(Path::new(&root), &a, &mut reader, &mut out)?;
    } else if matches!(a.cmd.as_str(), "move" | "rename" | "move:undo") {
        cli_move::run(Path::new(&root), &a, &mut reader, &mut out)?;
    } else if matches!(a.cmd.as_str(), "trash" | "history") || a.cmd.starts_with("history:") {
        cli_history::run(Path::new(&root), &a, &mut reader, &mut out)?;
    } else {
        execute(&a, &mut reader, &mut out)?;
    }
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
