mod cli_bases;
mod cli_bookmarks;
mod cli_capture;
mod cli_commands;
mod cli_files;
mod cli_history;
mod cli_inventory;
mod cli_journal;
mod cli_move;
mod cli_open;
mod cli_properties;
mod cli_publish;
mod cli_themes;
mod cli_vaults;
mod cli_workspace;
mod mcp_config;
mod saved_tabs;
mod sync_archive;
mod sync_server;
mod updates;
mod workspace_snapshot;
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
  Вместо --vault <путь> можно указать vault=<имя или ID> перед командой.
  Без выбора папки используется текущий каталог, если он является корнем
  недавнего хранилища. Иначе выбирается последнее активное окно CheKakObs.
  mcp:config       JSON для чтения без запуска сервера
  mcp:config --desktop   JSON для управления отдельным окном с правами пользователя
                         (запись файлов, буфер обмена, внешние приложения)
  open             [file=имя | path=документ | daily [date=ГГГГ-ММ-ДД]] [newtab | paneType=tab|split|down|window]
  random           [folder=папка] [newtab | paneType=tab|split|down|window]
  publish:add      [file=имя | path=путь.md | changed] подготовить публикацию
  publish:remove   [file=имя | path=путь.md] подготовить исключение заметки
                   Перед отправкой проверьте весь состав сайта в приложении.
  publish:site     сведения о последней подтверждённой отправке
  publish:list     [total] опубликованные исходники и изображения
  publish:status   [new] [changed] [deleted] [blocked] [total] изменения исходников
  publish:open     [file=имя | path=путь.md] [newtab | paneType=tab|split|down|window]
                   Состав публикации берётся из профиля без запроса к серверу.
                   Открытие страницы требует подтверждения в приложении.
  search:open      query=запрос [case]
  web              url=https://example.org [newtab | paneType=tab|split|down|window]
                   Адрес открывается после подтверждения в приложении.
  uri              (file=имя | path=документ | daily [date=ГГГГ-ММ-ДД]) [obsidian] [paneType=tab|split|down|window]
  search:uri       query=запрос [case] [obsidian]
                   Для open и uri можно задать fragment=заголовок, ^блок,
                   page=номер, t=секунды или имя представления Bases без начального #.
                   open, random и search:open запускают CheKakObs из папки ckobs.
                   uri и search:uri только печатают ссылку.
  random:path      [folder=папка] путь случайной заметки
  random:read      [folder=папка] содержимое случайной заметки
  daily:path       [date=ГГГГ-ММ-ДД]
  daily:read       [date=ГГГГ-ММ-ДД]
  unique           [name=название] [content=текст] [open] [paneType=тип] [confirm=токен]
  daily            [date=ГГГГ-ММ-ДД] [open] [paneType=тип] [confirm=токен]
                   Открыть существующую или подготовить создание по шаблону.
  daily:append, daily:prepend [date=ГГГГ-ММ-ДД] (content=текст | stdin)
                   [heading=раздел] [spacing=newline|inline|auto] [confirm=токен]
  templates        [total]
  template:read    (name=шаблон | path=шаблон.md) [resolve [title=название] | target=заметка.md]
  template:insert  (name=шаблон | template=путь_шаблона.md) [file=имя | path=путь.md] [prepend]
                   [heading=раздел] [spacing=newline|inline|auto] [confirm=токен]
  При вставке шаблона проверьте изменения свойств YAML до подтверждения.
  command          id=ID  передать встроенную команду или раскладку в главное окно
                   Действия за пределами навигации требуют подтверждения в окне.
  plugins          [type=core|community] [versions] [total]
  plugins:enabled  [type=core|community] [versions] [total]
  plugin           id=идентификатор [type=core|community]
                   Только модули и декларативные пакеты профиля CheKakObs.
  commands         [filter=начало_ID] [query=строка] [verbose] [native] [total]
  hotkeys          [filter=начало_ID] [query=строка] [chord=Ctrl+P] [all] [custom]
                   [conflicts] [unassigned] [verbose] [native] [total]
  hotkey           id=ID [verbose] [native]
                   command и hotkey принимают также известные ID из импорта Obsidian.
                   Каталог из сохранённых настроек, без запуска команд и расширений.
                   all включает команды без клавиш, custom оставляет переназначенные.
                   native показывает сочетания в обозначениях интерфейса.
  themes           [versions] [total] установленные темы оформления
  theme            [name=имя] активная или указанная тема
  theme:set        name=имя [confirm=код]  name= возвращает стандартную тему
  theme:install    name=имя [path=файл.css] [version=версия] [enable] [confirm=код]
                   Без path используется файл <имя>.css в текущей папке.
  theme:uninstall  name=имя [confirm=код]  удалить тему из общего профиля
  snippets         [total] сохранённые CSS-фрагменты приложения
  snippets:enabled [total] включённые CSS-фрагменты
  snippet:enable   name=имя [confirm=код] для всех хранилищ
  snippet:disable  name=имя [confirm=код] для всех хранилищ
  snippet:earlier  name=имя [confirm=код] на одну позицию выше
  snippet:later    name=имя [confirm=код] на одну позицию ниже
  vault            [info=name|path|files|folders|notes|size]
  recents          [total] последние документы из сохранённого профиля
  workspaces       [ids] [total] именованные рабочие пространства
  tab:open         [group=group-N] [file=путь] [view=тип]  новая вкладка
                   Без файла доступны empty, graph, localgraph. Группы из tabs.
                   С файлом доступны markdown, canvas, bases, pdf, image, audio,
                   video или localgraph для заметки.
  workspace:save   [name=имя]  сохранить текущую раскладку после проверки в окне
  workspace:delete name=имя  показать подтверждение удаления раскладки
  workspace:load, workspace:open  name=имя  открыть сохранённую раскладку после подтверждения
  workspace        дерево текущих вкладок или раскладка name=имя, параметры как у tabs
  tabs             [name=имя] [area=group-1] [type=markdown] [active] [selected] [pinned] [ids] [total]
                   Фильтры вкладок сохранённого сеанса сохраняют исходные номера.
                   selected показывает выбранную вкладку каждой группы и окна.
                   active показывает выбор активной группы главного окна.
                   type принимает markdown, canvas, bases, pdf, graph, web, media,
                   image, audio, video, empty, switcher и mirror.
  files            [folder=папка] [ext=md | ext=pdf | ext=*] [total]
  file             [file=заметка | path=путь_файла]
  move:batch       (paths=JSON | stdin) folder=папка/ [links=update|skip] [confirm=код]
                   JSON-массив путей, папки оканчиваются на /. Для корня укажите folder=/.
  move             [file=имя | path=путь] to=папка_или_путь [links=update|skip] [confirm=код]
  rename           [file=имя | path=путь] name=новое_имя [links=update|skip] [confirm=код]
  delete           [file=имя | path=путь.md] [confirm=код]  в корзину CheKakObs
  links:policy     [mode=ask|always | stdin] [confirm=код]  обновление ссылок в окне
                   stdin читает только alwaysUpdateLinks из переданного app.json.
  move:undo        [confirm=код]  отменить последний перенос или переименование
  folders          [folder=папка] [total]
  folder           [path=папка] [recursive] [info=files|folders|notes|size]
  bookmark         (file=путь [subpath=#раздел | subpath=#^блок] | folder=папка |
                    search=запрос | url=адрес) [title=подпись]  открыть форму закладки
  bookmarks        [type=file|folder|group|search|link|heading|block|graph] [query=текст]
                   [total] [format=tree|json|tsv]  закладки и группы CheKakObs
  bases            [folder=папка] [total] [format=text|json]
  base:create      [file=имя | path=путь.base] [view=имя | index=N] [name=имя]
                   [content=текст] [open] [newtab] [confirm=токен] [format=text|json]
  base:views       [file=имя | path=путь.base] [total] [format=text|json]
  base:query       [file=имя | path=путь.base] [view=имя | index=N с единицы]
                   [total | limit=N] [format=json|csv|tsv|md|paths]
                   [separator=comma|semicolon только для CSV]
  trash            [query=имя] [total]  записи корзины CheKakObs
  trash:folder     path=папка/ [version=N] [to=новая-папка/ [confirm=токен]]
  sync             [on | off] [format=text|json] состояние, возобновление или пауза передачи
  sync:status      syncRoot=папка_сервера
  sync:deleted     syncRoot=папка_сервера [total]
  sync:open        (syncRoot=папка_сервера | syncUrl=https://сервер/vault/) [file=имя | path=путь.md | deleted (HTTPS)] [format=json]
  sync:history     syncRoot=папка_сервера [file=имя | path=путь.md] [before=N | total]
  sync:read        syncRoot=папка_сервера [file=имя | path=путь.md] version=N [key-stdin] [format=json]
  sync:restore     syncRoot=папка_сервера [file=имя | path=путь.md] version=N [confirm=токен]
                   восстановление на сервере CheKak Sync, локальная заметка не изменяется
  history:open     [file=имя | path=путь]  открыть архив в приложении
  diff             [file=имя | path=путь] [from=N [to=M]] [filter=local|sync]
                   [syncRoot=абсолютный_путь_к_базе_CheKak_Sync] [key-stdin]
  history:list, history:paths [query=имя | currentPath=путь] [total]  пути заметок, холстов и баз в локальном архиве
  history          [file=имя | path=путь] [total]  версии от новых к старым
  history:read     [file=имя | path=путь] [version=N] по умолчанию 1
  history:diff     (file=имя | path=путь) version=N [against=M вместо файла на диске]
  history:restore  (file=имя | path=путь) version=N to=копия [reviewed] [confirm=токен]
                   для .canvas и .base после проверки полей добавьте reviewed к confirm
  read             [file=имя | path=путь]  Markdown, Canvas или Bases
  outline          [file=имя | path=путь.md] [format=tree|md|json] [total]
  links [file=имя | path=путь.md] [query=фильтр] [counts] [total] [format=tsv|json|csv]
  backlinks [file=имя | path=путь.md] [canvas] [counts] [total] [format=tsv|json|csv]
                   canvas добавляет ссылки из текстовых и файловых карточек.
  tasks            [active | file=имя | path=путь.md | daily [date=ГГГГ-ММ-ДД]] [todo | done | status=символ] [verbose] [total] [format=text|json|tsv|csv]
  task             ref=путь.md:строка | [file=имя | path=путь.md | daily [date=ГГГГ-ММ-ДД]] line=N [format=text|json|tsv|csv]
                   [toggle | done | todo | status=символ] [confirm=токен]
  unresolved       [counts] [verbose] [fragments] [total] [format=tsv|json|csv]
  orphans          [canvas] [total]
  deadends         [total]
  wordcount        [file=имя | path=путь.md] [words] [characters]
  properties       [active | file=имя | path=путь.md] [name=ключ] [nested] [sort=count] [counts] [total] [format=yaml|json|tsv]
  properties:recovery [format=text|json] [total] (журналы свойств и Bases, только чтение)
  property:read    name=ключ [file=имя | path=путь.md] [index=N] [format=text|json|yaml]
  property:set     name=ключ [file=имя | path=путь.md] value=значение [type=тип | index=N]
  property:move-field name=ключ [file=имя | path=путь.md] to=M (позиция поля с единицы)
  property:move    name=ключ [file=имя | path=путь.md] index=N to=M (с единицы)
  property:append  name=ключ [file=имя | path=путь.md] value=элемент
  property:remove  name=ключ [file=имя | path=путь.md] [index=N с единицы]
  property:rename  name=ключ [file=имя | path=путь.md] to=новый_ключ
  property:convert name=ключ [file=имя | path=путь.md] type=тип
                   text, number, date, datetime, checkbox, list (JSON-массив строк)
                   Для записи свойства повторите команду с confirm=токен
  aliases          [active | file=имя | path=путь.md] [verbose] [total]
  tag              name=метка [nested] [canvas] [files | verbose] [total]
  tags             [active | file=имя | path=путь.md | path=путь.canvas | canvas] [sort=count] [counts] [total]
  search           query=запрос [path=папка] [case] [canvas] [attachments] [limit=N] [total]
  search:context   query=запрос [path=папка] [case] [canvas] [attachments] [limit=N]
                   canvas включает карточки и связи. attachments ищет по file: и path: без чтения содержимого.
  create           (name=имя | path=путь.md) [content=текст | stdin | template=шаблон] [overwrite] [confirm=токен]
  append, prepend  [file=имя | path=путь.md] (content=текст | stdin)
                   Для обычных и ежедневных заметок inline равнозначен spacing=inline.
                   После записи create, append и prepend поддерживают open, newtab
                   и paneType=tab|split|down|window.
                   [heading=раздел] [spacing=newline|inline|auto] [confirm=токен]
Если путь для чтения опущен, используется активный документ главного окна,
при закрытом хранилище — последняя сохранённая раскладка. Читается версия на диске.
Для tags, aliases, tasks и properties без пути укажите active для выбора вкладки.
Вместо file или path можно указать daily [date=ГГГГ-ММ-ДД] для file, read, outline,
links, backlinks, task, tasks, wordcount, properties, property:*, aliases и tags.
Пути относительно хранилища через /. Запись Markdown только с confirm из предпросмотра.
Без открытия хранилища:
  ckobs version, ckobs --version
  ckobs vaults [verbose] [ids] [total] [format=json]  недавние хранилища
  ckobs vault:open name=<имя или ID> [format=json]  открыть или активировать окно
  ckobs choose-vault   открыть окно выбора хранилища
  ckobs publish:init <новая папка сайта>
  ckobs publish:serve <папка сайта> <сертификат.pem> <ключ.pem> [IP:порт]
  ckobs sync:key   создать случайный ключ шифрования содержимого
  ckobs sync:init <новая папка базы>
  ckobs sync:serve <папка базы> <сертификат.pem> <ключ.pem> [IP:порт]
  ckobs sync:backup <папка базы> <новая папка копии>
  ckobs sync:read <папка базы> <путь заметки> <номер версии сервера> [key-stdin]
  ckobs sync:status <папка базы>  состояние базы и объём данных
  ckobs sync:deleted <папка базы> [total]  удалённые файлы и номера версий
  ckobs sync:history <папка базы> <путь файла> [total | до номера версии]
  ckobs sync:restore <папка базы> <путь файла> <версия> <текущая версия>
  ckobs install:check [format=json|text]  (локальный комплект)
  ckobs update:check [preview] [verify=путь] [lang=ru|en]  (запрос к GitHub)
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
            "themes" => ("", "versions total", "text json"),
            "theme" => ("name", "", "text json"),
            "theme:set" | "theme:uninstall" => ("name confirm", "", "text json"),
            "theme:install" => ("name path version confirm", "enable", "text json"),
            "open" => ("file path paneType fragment", "newtab", "text json"),
            "random" => ("folder paneType", "newtab", "text json"),
            "tab:open" => ("file group view", "", "text json"),
            "publish:add" => ("file path", "changed", "text json"),
            "publish:remove" => ("file path", "", "text json"),
            "publish:site" => ("", "", "text json"),
            "publish:list" => ("", "total", "text json"),
            "publish:status" => ("", "new changed deleted blocked total", "text json"),
            "publish:open" => ("file path paneType", "newtab", "text json"),
            "web" => ("url paneType", "newtab", "text json"),
            "search:open" => ("query", "case", "text json"),
            "uri" => ("file path paneType fragment", "obsidian", "text json"),
            "search:uri" => ("query", "case obsidian", "text json"),
            "random:path" | "random:read" => ("folder", "", "text json"),
            "unique" => ("name content paneType confirm", "open newtab", "text json"),
            "daily" => ("date paneType confirm", "open newtab", "text json"),
            "daily:path" | "daily:read" => ("date", "", "text json"),
            "daily:append" | "daily:prepend" => (
                "date content heading spacing paneType confirm",
                "stdin inline open newtab",
                "text json",
            ),
            "templates" => ("", "total", "text json"),
            "template:read" => ("name path target title", "resolve", "text json"),
            "template:insert" => (
                "name template file path heading spacing confirm",
                "prepend",
                "text json",
            ),
            "create" => (
                "name path content template paneType confirm",
                "stdin overwrite open newtab",
                "text json",
            ),
            "append" | "prepend" => (
                "file path content heading spacing paneType confirm",
                "stdin inline open newtab",
                "text json",
            ),
            "files" => ("folder ext", "total", "text json"),
            "file" => ("file path", "", "text json"),
            "move" => ("file path to links confirm", "", "text json"),
            "move:batch" => ("paths folder links confirm", "stdin", "text json"),
            "rename" => ("file path name links confirm", "", "text json"),
            "links:policy" => ("mode confirm", "stdin", "text json"),
            "move:undo" => ("confirm", "", "text json"),
            "delete" => ("file path confirm", "", "text json"),
            "folders" => ("folder", "total", "text json"),
            "plugins" | "plugins:enabled" => ("type", "versions total", "text json"),
            "plugin" => ("id type", "", "text json"),
            "commands" => ("filter query", "verbose native total", "text json"),
            "hotkeys" => (
                "filter query chord",
                "all custom conflicts unassigned verbose native total",
                "text json",
            ),
            "command" => ("id", "", "text json"),
            "hotkey" => ("id", "verbose native", "text json"),
            "snippets" | "snippets:enabled" => ("", "total", "text json"),
            "snippet:enable" | "snippet:disable" | "snippet:earlier" | "snippet:later" => {
                ("name confirm", "", "text json")
            }
            "vault" => ("info", "", "text json"),
            "recents" => ("", "total", "text json"),
            "workspaces" => ("", "ids total", "text json"),
            "workspace:save" | "workspace:delete" | "workspace:load" | "workspace:open" => {
                ("name", "", "text json")
            }
            "workspace" | "tabs" => (
                "name area type",
                "ids total active selected pinned",
                "text json",
            ),
            "folder" => ("path info", "recursive", "text json"),
            "bases" => ("folder", "total", "text json"),
            "base:create" => (
                "file path view index name content confirm",
                "open newtab",
                "text json",
            ),
            "base:views" => ("file path", "total", "text json"),
            "base:query" => (
                "file path view index limit separator",
                "total",
                "json csv tsv md paths",
            ),
            "bookmark" => ("file folder subpath search url title", "", "text json"),
            "bookmarks" => ("type query", "total", "tree json tsv"),
            "trash:folder" => ("path version to confirm", "", "text json"),
            "trash" => ("query", "total", "text json"),
            "history:list" | "history:paths" => ("query currentPath", "total", "text json"),
            "history" => ("file path", "total", "text json"),
            "sync" => ("", "on off", "text json"),
            "sync:status" => ("syncRoot", "", "json"),
            "sync:deleted" => ("syncRoot", "total", "json"),
            "sync:history" => ("syncRoot file path before", "total", "json"),
            "sync:read" => ("syncRoot file path version", "key-stdin", "text json"),
            "sync:restore" => ("syncRoot file path version confirm", "", "json"),
            "sync:open" => ("syncRoot syncUrl file path", "deleted", "text json"),
            "history:open" => ("file path", "", "text json"),
            "diff" => (
                "file path from to filter syncRoot",
                "key-stdin",
                "text json",
            ),
            "history:read" => ("file path version", "", "text json"),
            "history:diff" => ("file path version against", "", "text json"),
            "history:restore" => ("file path version to confirm", "reviewed", "text json"),
            "read" => ("file path", "", "text json"),
            "outline" => ("file path", "total", "tree md json"),
            "tasks" => (
                "file path status",
                "todo done verbose total active",
                "text json tsv csv",
            ),
            "task" => (
                "ref file path line status confirm",
                "toggle done todo",
                "text json tsv csv",
            ),
            "unresolved" => ("", "counts verbose fragments total", "tsv json csv"),
            "orphans" => ("", "canvas total", "text json"),
            "deadends" => ("", "total", "text json"),
            "links" => ("file path query", "counts total", "tsv json csv"),
            "backlinks" => ("file path", "counts total canvas", "tsv json csv"),
            "wordcount" => ("file path", "words characters", "text json"),
            "properties" => (
                "file path name sort",
                "counts total active nested",
                "yaml json tsv",
            ),
            "properties:recovery" => ("", "total", "text json"),
            "property:read" => ("file path name index", "", "text json yaml"),
            "property:set" => ("file path name value type index confirm", "", "text json"),
            "property:move-field" => ("file path name to confirm", "", "text json"),
            "property:move" => ("file path name index to confirm", "", "text json"),
            "property:append" => ("file path name value confirm", "", "text json"),
            "property:remove" => ("file path name index confirm", "", "text json"),
            "property:rename" => ("file path name to confirm", "", "text json"),
            "property:convert" => ("file path name type confirm", "", "text json"),
            "aliases" => ("file path", "verbose total active", "tsv json"),
            "tag" => ("name", "nested canvas files verbose total", "text json"),
            "tags" => ("file path sort", "canvas counts total active", "tsv json"),
            "search" => (
                "query path limit",
                "case canvas attachments total",
                "text json",
            ),
            "search:context" => ("query path limit", "case canvas attachments", "text json"),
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
                | "history:open"
                | "diff"
                | "history:read"
                | "history:restore"
                | "history:diff"
        ) || cmd.starts_with("property:");
        Self::options(cmd, args, values, flags, formats, journal_target)
    }
    fn options(
        cmd: String,
        args: impl Iterator<Item = String>,
        values: &str,
        flags: &str,
        formats: &str,
        journal_target: bool,
    ) -> Result<Self> {
        let mut params = BTreeMap::new();
        for arg in args {
            let (key, value) = match arg.split_once('=') {
                Some((k, v))
                    if (!v.is_empty()
                        || (cmd == "property:set" && k == "value")
                        || (cmd == "theme:set" && k == "name"))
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
        if params.contains_key("inline") && params.contains_key("spacing") {
            return Err("Выберите либо inline, либо spacing".into());
        }
        if params.remove("inline").is_some() {
            params.insert("spacing".into(), "inline".into());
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
    fn link(&mut self, a: &Args, target: &str, count: usize) -> Result<()> {
        let counts = a.has("counts");
        if a.format != "csv" {
            return self.label(target, count, counts);
        }
        let n = count.to_string();
        let fields = [target, n.as_str()];
        self.row(
            &cli_inventory::record("csv", &fields[..1 + usize::from(counts)]),
            || Value::Null,
        )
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
    let search = r.local_search(&q, a.has("canvas"), a.has("attachments"))?;
    for path in search.paths() {
        if matched >= limit {
            break;
        }
        if !path.starts_with(&prefix) {
            continue;
        }
        let Some(result) = search
            .matches(path, context)
            .map_err(|e| format!("{path} · {e}"))?
        else {
            continue;
        };
        matched += 1;
        count += result.count;
        if !context {
            out.row(path, || json!(path))?;
            continue;
        }
        let mut lines = result.lines().peekable();
        if lines.peek().is_none() {
            out.row(path, || json!({"path":path,"line":null,"text":null}))?;
            continue;
        }
        for (line, s, target) in lines {
            let Some(target) = target else {
                out.row(
                    &format!("{path}:{line}: {s}"),
                    || json!({"path":path,"line":line,"text":s}),
                )?;
                continue;
            };
            let (kind, id) = match target {
                vault::CanvasMatch::Node(id) => ("node", id),
                vault::CanvasMatch::Edge(id) => ("edge", id),
            };
            out.row(
                &format!("{path}:{line} [{kind} {id:?}]: {s}"),
                || json!({"path":path,"line":line,"text":s,"canvas":{"kind":kind,"id":id}}),
            )?;
        }
    }
    out.finish(count)
}

fn execute(a: &Args, r: &mut VaultReader, out: &mut Output<'_>) -> Result<()> {
    match a.cmd.as_str() {
        "themes" | "theme" | "theme:set" | "theme:install" | "theme:uninstall" => {
            return cli_themes::run(a, r, out);
        }
        "publish:site" | "publish:list" | "publish:status" => return cli_publish::run(a, r, out),
        "plugins" | "plugins:enabled" | "plugin" => return cli_commands::plugins(a, r, out),
        "commands" | "hotkeys" | "hotkey" => return cli_commands::run(a, r, out),
        "snippets" | "snippets:enabled" | "snippet:enable" | "snippet:disable"
        | "snippet:earlier" | "snippet:later" => {
            return cli_workspace::snippets(a, r, out);
        }
        "links:policy" => return cli_move::policy(a, r, out),
        "bookmarks" => return cli_bookmarks::run(a, r, out),
        "search" | "search:context" => return scan(a, r, out),
        "vault" | "read" | "file" | "files" | "folder" | "folders" => {
            return cli_files::run(a, r, out);
        }
        "bases" | "base:views" | "base:query" => return cli_bases::run(a, r, out),
        "task" | "tasks" => return cli_inventory::tasks(a, r, out),
        "unresolved" => return cli_inventory::unresolved(a, r, out),
        "backlinks" | "orphans" | "deadends" => {
            let target = if a.cmd == "backlinks" {
                Some(a.note(r)?.0)
            } else {
                None
            };
            let mut boards = std::collections::BTreeMap::new();
            let mut linked = std::collections::BTreeSet::new();
            match (a.has("canvas"), target.as_deref()) {
                (true, Some(path)) => boards = r.local_canvas_backlinks(path)?,
                (true, None) => linked = r.local_canvas_targets()?,
                (false, _) => r.refresh(|| false)?,
            }
            let mut candidates = std::collections::BTreeSet::new();
            if a.cmd == "orphans" {
                candidates.extend(r.paths().filter(|p| !linked.contains(*p)).map(String::from));
            }
            let mut count = 0;
            for source in r.paths() {
                let targets = r
                    .note_links(source)
                    .map_err(|e| format!("{source} · {e}"))?;
                if let Some(path) = &target {
                    if let Some(&hits) = targets.get(path) {
                        out.link(a, source, hits)?;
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
            for (source, hits) in boards {
                out.link(a, &source, hits)?;
                count += hits;
            }
            for path in candidates {
                out.row(&path, || json!(path))?;
                count += 1;
            }
            return out.finish(count);
        }
        "properties" | "property:read" | "properties:recovery" => {
            return cli_properties::execute(a, r, out);
        }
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
            let mut count = 0;
            r.visit_local_tags(a.has("canvas"), |path, tags| {
                if tags.contains(name, a.has("nested")) {
                    if a.has("files") || a.has("verbose") {
                        out.row(path, || json!(path))?;
                    }
                    count += 1;
                }
                Ok(())
            })?;
            if out.total || a.has("files") || a.has("verbose") {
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
            if a.has("canvas") && (a.has("path") || a.has("file")) {
                return Err("Для одного файла укажите только file или path без canvas".into());
            }
            if let Some(path) = a
                .get("path")
                .filter(|p| p.to_ascii_lowercase().ends_with(".canvas"))
                && !a.has("file")
            {
                catalog.update(path, r.local_canvas_tags(path)?);
            } else if a.has("path") || a.has("file") {
                let (path, text) = a.note(r)?;
                catalog.update(&path, NoteTags::parse(&text));
            } else {
                r.visit_local_tags(a.has("canvas"), |path, tags| {
                    catalog.update(path, tags);
                    Ok(())
                })?;
            }
            let rows = catalog.rows(false, frequency, &Default::default());
            for row in &rows {
                out.label(&row.name, row.count, a.has("counts"))?
            }
            return out.finish(rows.len());
        }
        _ => (),
    }
    let (_, text) = a.note(r)?;
    match a.cmd.as_str() {
        "outline" => {
            let headings = vault::navigation_outline(&text);
            for h in &headings {
                let label = if a.format == "md" {
                    format!("{} {}", "#".repeat(h.level), h.title)
                } else {
                    format!("{}{}", "  ".repeat(h.depth), h.title)
                };
                out.row(
                    &label,
                    || json!({"title":h.title,"line":h.row+1,"level":h.level,"nested":h.nested,"depth":h.depth}),
                )?;
            }
            out.finish(headings.len())
        }
        "links" => {
            let mut links = vault::outgoing(&text);
            if let Some(q) = a.get("query") {
                let filter = vault::OutgoingFilter::new(q);
                links.retain(|link| filter.matches_in(link, &text));
            }
            for link in &links {
                out.link(a, &link.target, link.count)?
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
    let mut args = std::env::args_os().skip(1).peekable();
    let first = args.next();
    if first.is_none()
        || first
            .as_deref()
            .is_some_and(|v| v == "--help" || v == "-h" || v == "help")
    {
        return writeln!(io::stdout().lock(), "{HELP}").map_err(|e| e.to_string());
    }
    let first = first.unwrap();
    if (first == "--version" || first == "version") && args.len() == 0 {
        return writeln!(io::stdout().lock(), "ckobs {}", env!("CARGO_PKG_VERSION"))
            .map_err(|e| e.to_string());
    }
    if let Some(cmd) = first
        .to_str()
        .filter(|cmd| cmd.starts_with("sync:") || matches!(*cmd, "publish:init" | "publish:serve"))
    {
        // Preserve positional server commands, including non-UTF8 directory names.
        if cmd != "sync:open"
            && (!sync_server::named::supports(cmd)
                || args
                    .peek()
                    .is_none_or(|first| Path::new(first).is_absolute()))
        {
            return sync_server::run(cmd, args.collect());
        }
    }
    if first == "vaults" || first == "vault:open" {
        return cli_vaults::run(first == "vault:open", args);
    }
    if first == "choose-vault" {
        if args.next().is_some() {
            return Err("Команда choose-vault не принимает параметры".into());
        }
        return cli_open::choose_vault();
    }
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
            return Err("Проверьте состав установленного комплекта и системные зависимости".into());
        }
        return Ok(());
    }
    if first == "update:check" {
        let mut preview = false;
        let mut verify = None;
        let mut language = None;
        for arg in args {
            if arg == "preview" && !preview {
                preview = true;
            } else if arg == "lang=en" && language.is_none() {
                language = Some(vault::UiLanguage::En);
            } else if arg == "lang=ru" && language.is_none() {
                language = Some(vault::UiLanguage::Ru);
            } else if let Some(path) = arg
                .to_str()
                .and_then(|s| s.strip_prefix("verify="))
                .filter(|s| !s.is_empty() && verify.is_none())
            {
                verify = Some(path.to_owned());
            } else {
                return Err(
                    "Использование — ckobs update:check [preview] [verify=путь] [lang=ru|en]"
                        .into(),
                );
            }
        }
        let lang = language.unwrap_or_default();
        let localize = |message| updates::localized_error(message, lang);
        let report = updates::check(preview).map_err(localize)?;
        let verified_asset = if let Some(path) = verify.as_deref() {
            let path = Path::new(path);
            let (release, asset) = report.asset_for(path).map_err(localize)?;
            asset.verify(path).map_err(localize)?;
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
                "recommended":r.recommended().map(|a|&a.name),
                "recommendedUrl":r.recommended_url()
            })),
            "target":updates::TARGET,
            "recommended":platform.and_then(updates::Release::recommended).map(|a|&a.name),
            "recommendedUrl":platform.and_then(updates::Release::recommended_url),
            "latestRecommended":report.latest.as_ref().filter(|r|r.newer()).and_then(|r|r.recommended()).map(|a|&a.name),
            "matchingAssets":report.latest.as_ref().map(|r|r.matching().count()),
            "current":updates::CURRENT,
            "latest":report.latest.as_ref().map(|r|&r.tag),
            "available":report.latest.as_ref().map(updates::Release::newer),
            "url":report.url(),"status":report.status_in(lang),"limited":report.limited,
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
    let (root, command) = if first == "--vault" {
        (Some(args.next().ok_or("Нет папки")?), None)
    } else if let Some(name) = first.to_str().and_then(|s| s.strip_prefix("vault=")) {
        (Some(cli_vaults::resolve(name)?.into_os_string()), None)
    } else {
        (None, Some(first))
    };
    let args = command
        .into_iter()
        .chain(args)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "Неверная кодировка аргумента")
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if args.first().is_some_and(|s| s == "mcp:config") {
        let root = root.ok_or("Для конфигурации MCP укажите --vault или vault=<имя или ID>")?;
        let config = match &args[1..] {
            [] => mcp_config::for_folder(Path::new(&root))?,
            [flag] if flag == "--desktop" => mcp_config::for_window(Path::new(&root))?,
            _ => return Err("Использование — ckobs --vault <папка> mcp:config [--desktop]".into()),
        };
        return writeln!(io::stdout().lock(), "{config}").map_err(|e| e.to_string());
    }
    let mut args = args.into_iter();
    let mut a = Args::parse(args.next().ok_or("Нет команды")?, args)?;
    if sync_server::named::supports(&a.cmd) {
        return sync_server::named::run(a, root.as_deref().map(Path::new));
    }
    let (root, live) = match root {
        Some(path) => (path, false),
        None => {
            let (path, live) = cli_vaults::current()?;
            (path.into_os_string(), live)
        }
    };
    let mut reader = VaultReader::open(Path::new(&root))?;
    if a.cmd == "sync" {
        let paused = match (a.has("on"), a.has("off")) {
            (true, true) => return Err("Выберите on или off".into()),
            (true, false) => Some(false),
            (false, true) => Some(true),
            (false, false) => None,
        };
        let state = vault::pair::SyncState::for_reader(&reader, paused)?;
        let text = if state.paused {
            "Передача приостановлена"
        } else {
            "Передача разрешена после подтверждения плана"
        };
        return cli_open::print(&a, text, json!(state));
    }
    if a.has("daily") {
        // Resolve once per invocation, before a list command can fall back to
        // the whole vault. Write confirmations bind the exact resolved path.
        let path = reader.daily_path(a.get("date"))?;
        a.params.insert("path".into(), path);
    }
    let cursor_template = a.cmd == "template:insert" && !a.has("path") && !a.has("file");
    cli_workspace::resolve_active(&mut a, &reader, Path::new(&root), live)?;
    if cursor_template {
        return cli_open::run(Path::new(&root), &a, &mut reader);
    }
    if a.cmd == "base:create" {
        return cli_bases::create(Path::new(&root), &a, &reader);
    }
    if matches!(
        a.cmd.as_str(),
        "open"
            | "random"
            | "search:open"
            | "uri"
            | "search:uri"
            | "command"
            | "workspace:open"
            | "workspace:load"
            | "bookmark"
            | "history:open"
            | "sync:open"
            | "tab:open"
            | "workspace:save"
            | "workspace:delete"
            | "web"
            | "publish:open"
            | "publish:add"
            | "publish:remove"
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
    if matches!(
        a.cmd.as_str(),
        "workspace" | "workspaces" | "tabs" | "recents"
    ) {
        cli_workspace::run(Path::new(&root), &a, &reader, &mut out)?;
    } else if a.cmd == "delete" {
        cli_history::recycle(Path::new(&root), &a, &mut reader, &mut out)?;
    } else if matches!(
        a.cmd.as_str(),
        "move" | "move:batch" | "rename" | "move:undo"
    ) {
        cli_move::run(Path::new(&root), &a, &mut reader, &mut out)?;
    } else if matches!(
        a.cmd.as_str(),
        "trash" | "trash:folder" | "history" | "diff"
    ) || a.cmd.starts_with("history:")
    {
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
