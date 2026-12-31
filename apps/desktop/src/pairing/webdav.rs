use super::*;
mod s3;
use base64::Engine;
use vault::pair::webdav::{
    Direction, Endpoint, Git, Inventory, MAX_BATCH, MAX_BYTES, MAX_RESPONSE, PROPFIND, Resolution,
    Transfer,
};

#[derive(PartialEq, Eq)]
enum Transport {
    WebDav,
    Git,
    S3,
    Hosted,
}

pub(super) struct Remote {
    pub(super) hosted: bool,
    address: Entity<InputState>,
    login: Entity<InputState>,
    pub(super) branch: Option<Entity<InputState>>,
    password: Entity<InputState>,
    sync_key: Entity<InputState>,
    pub(super) key_id: Option<String>,
    s3: Option<s3::Fields>,
    pub(super) inventory: Option<Inventory>,
    ticket: Option<Arc<()>>,
    pub(super) selected: Option<Vec<Transfer>>,
    pub(super) marked: std::collections::BTreeSet<String>,
}

impl Remote {
    pub(super) fn is_s3(&self) -> bool {
        self.s3.is_some()
    }
    fn secret_inputs(&self) -> Div {
        if let Some(fields) = &self.s3 {
            fields.secrets(&self.password)
        } else {
            div().child(Input::new(&self.password))
        }
    }
    fn fields(&self) -> impl Iterator<Item = &Entity<InputState>> {
        [&self.address, &self.login, &self.password, &self.sync_key]
            .into_iter()
            .chain(self.branch.iter())
            .chain(self.s3.iter().flat_map(s3::Fields::inputs))
    }
    pub(super) fn move_report(&self) -> Option<&vault::pair::MoveLinks> {
        let [_, old] = self.selected.as_deref()? else {
            return None;
        };
        if old.resolution() != Some(Resolution::Remove) {
            return None;
        }
        self.inventory.as_ref()?.move_links(&old.path)
    }

    pub(super) fn reset_password(
        &mut self,
        lang: vault::UiLanguage,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        if let Some(fields) = &mut self.s3 {
            self.password = field("Secret access key", true, cx, w);
            fields.token = field(
                lang.text(
                    "Временный токен сессии, если есть",
                    "Session token, if applicable",
                ),
                true,
                cx,
                w,
            );
        } else {
            self.password = field(lang.text("Пароль приложения", "App password"), true, cx, w);
        }
    }
    pub(super) fn composing(&self, cx: &App) -> bool {
        self.fields().any(|e| e.read(cx).is_composing())
    }

    fn focused(&self, w: &Window, cx: &App) -> bool {
        self.fields()
            .any(|e| e.read(cx).focus_handle(cx).is_focused(w))
    }
}

impl Panel {
    pub(crate) fn remote_input(&self, w: &Window, cx: &App, escape: bool) -> bool {
        self.remote
            .as_ref()
            .is_some_and(|r| r.focused(w, cx) && (!escape || r.composing(cx)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    List,
    Compare,
    PreviewMove,
    Confirm,
    ConfirmWithLinks,
}

#[expect(
    clippy::too_many_arguments,
    reason = "The worker takes an owned snapshot and independent cancellation and progress handles"
)]
fn scan(
    endpoint: Endpoint,
    local: Option<Arc<Vault>>,
    transfer: Option<Vec<Transfer>>,
    operation: Operation,
    previous: Option<Inventory>,
    progress: Arc<Progress>,
    login: String,
    password: String,
    branch: Option<String>,
    s3_fields: Option<(String, String, String)>,
    selection: vault::pair::Selection,
    attachments: bool,
    ticket: std::sync::Weak<()>,
) -> vault::Result<Inventory> {
    use ureq::http::{HeaderValue, Request};
    let preview = operation == Operation::PreviewMove;
    let repair = operation == Operation::ConfirmWithLinks;
    let git = branch
        .as_deref()
        .map(|name| Git::connect(&endpoint, name, &login, &password))
        .transpose()?;
    let bucket = s3_fields
        .map(|(region, prefix, token)| {
            vault::pair::webdav::S3::new(
                &endpoint,
                region,
                prefix,
                login.clone(),
                password.clone(),
                token,
            )
        })
        .transpose()?;
    let auth = if bucket.is_some() || git.is_some() || login.is_empty() && password.is_empty() {
        None
    } else {
        if login.is_empty() || login.contains(':') {
            return Err("Проверьте имя пользователя WebDAV".into());
        }
        let encoded =
            base64::engine::general_purpose::STANDARD.encode(format!("{login}:{password}"));
        let mut h = HeaderValue::from_str(&format!("Basic {encoded}"))
            .map_err(|_| "WebDAV · авторизация")?;
        h.set_sensitive(true);
        Some(h)
    };
    let login = if let Some(bucket) = &bucket {
        bucket.account()
    } else if let Some(name) = branch {
        format!("git\0{name}\0{login}")
    } else {
        login
    };
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .allow_non_standard_methods(true)
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .build()
        .new_agent();
    let s3 = bucket.map(|bucket| s3::Client {
        bucket,
        agent: &agent,
    });
    let s3_list = |request| {
        if ticket.strong_count() == 0 || (preview && progress.stopping()) {
            return Err("Отменено".into());
        }
        s3.as_ref().ok_or("Нет подключения S3")?.list(request)
    };
    let list = |url: &str| {
        if ticket.strong_count() == 0 || (preview && progress.stopping()) {
            return Err("Отменено".into());
        }
        let mut request = Request::builder()
            .method("PROPFIND")
            .uri(url)
            .header("Depth", "1")
            .header("Content-Type", "application/xml; charset=utf-8");
        if let Some(value) = &auth {
            request = request.header("Authorization", value.clone());
        }
        let request = request
            .body(PROPFIND)
            .map_err(|_| "Проверьте адрес WebDAV")?;
        let mut response = agent.run(request).map_err(|e| match e {
            ureq::Error::StatusCode(code) => format!("WebDAV · HTTP {code}"),
            _ => "Не удалось получить ответ WebDAV по HTTPS".to_owned(),
        })?;
        if response.status().as_u16() != 207 {
            return Err(format!(
                "WebDAV · ожидался HTTP 207, получен {}",
                response.status().as_u16()
            ));
        }
        if let Some(mode) = response.headers().get("x-chekakobs-protection")
            && mode.as_bytes() != b"empty"
            && mode.as_bytes() != endpoint.key_id().unwrap_or("plain").as_bytes()
        {
            return Err("Ключ или режим шифрования отличается от истории CheKak Sync".into());
        }
        response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE as u64)
            .read_to_vec()
            .map_err(|_| "Не удалось прочитать список WebDAV в пределах 8 МиБ".to_owned())
    };
    let Some(local) = local else {
        if let Some(s3) = &s3 {
            return s3.bucket.scan(&selection, attachments, s3_list);
        }
        if let Some(git) = &git {
            return git.scan(&selection, attachments);
        }
        return endpoint.scan(&selection, attachments, list);
    };
    // Keep one lease across comparison, staging, remote publication and
    // verification, including both halves of a move and optional link fixes.
    let policy = if transfer.is_some() && !preview {
        Some(local.transfer_scope(&selection)?)
    } else {
        if local.workspace()?.pair_selection != selection {
            return Err("Исключения изменились. Повторите сравнение".into());
        }
        None
    };
    let check = || -> vault::Result<()> {
        if ticket.strong_count() == 0 || (preview && progress.stopping()) {
            Err("Отменено".into())
        } else {
            Ok(())
        }
    };
    let get = |url: &str, tag: &str, length: usize| {
        check()?;
        if let Some(s3) = &s3 {
            return s3.get(url, tag, length);
        }
        if let Some(git) = &git {
            return git.get(url, tag, length);
        }
        let mut request = Request::builder()
            .method("GET")
            .uri(url)
            .header("Accept-Encoding", "identity")
            .header("If-Match", tag);
        if let Some(value) = &auth {
            request = request.header("Authorization", value.clone());
        }
        let mut response = agent
            .run(request.body(()).map_err(|_| "Адрес WebDAV")?)
            .map_err(|e| match e {
                ureq::Error::StatusCode(code) => format!("WebDAV · HTTP {code}"),
                _ => "Ошибка чтения файла WebDAV".to_owned(),
            })?;
        if response.status().as_u16() != 200
            || response
                .headers()
                .get("etag")
                .is_none_or(|value| value.as_bytes() != tag.as_bytes())
        {
            return Err("Версия WebDAV не подтверждена. Повторите сравнение".into());
        }
        response
            .body_mut()
            .with_config()
            .limit(length as u64)
            .read_to_vec()
            .map_err(|_| "Не удалось прочитать файл WebDAV в пределах ожидаемого размера".into())
    };
    let compare = |previous: Option<&Inventory>, targets: &[Transfer]| {
        if let Some(git) = &git {
            return git.compare(
                &local,
                &login,
                &selection,
                attachments,
                previous,
                targets,
                check,
            );
        }
        if let Some(s3) = &s3 {
            return s3.bucket.compare(
                &local,
                &selection,
                attachments,
                previous,
                targets,
                check,
                s3_list,
                get,
            );
        }
        endpoint.compare(
            &local,
            &login,
            &selection,
            attachments,
            previous,
            targets,
            check,
            list,
            get,
        )
    };
    let mut fresh = compare(previous.as_ref(), transfer.as_deref().unwrap_or_default())?;
    if preview
        && !matches!(transfer.as_deref(), Some([_, old]) if old.resolution()==Some(Resolution::Remove))
    {
        return Err("Не выбран перенос".into());
    }
    let Some(transfer) = transfer else {
        return Ok(fresh);
    };
    if git.is_some()
        && previous.as_ref().and_then(|i| i.git_commit.as_ref()) != fresh.git_commit.as_ref()
    {
        return Err("Ветка Git изменилась. Повторите сравнение".into());
    }
    if local.workspace()?.pair_selection != selection {
        return Err("Исключения изменились. Повторите сравнение".into());
    }
    let apply = |state: &Inventory, plan: &[Transfer], target: Option<&str>| {
        if let Some(git) = &git {
            git.verify()?;
        }
        endpoint.apply_batch(
            policy.as_ref().ok_or("Передача не подтверждена")?,
            &login,
            state,
            plan,
            target,
            get,
            |url, tag, bytes| {
                check()?;
                if let Some(s3) = &s3 {
                    return s3.put(url, tag, bytes);
                }
                if let Some(git) = &git {
                    return git.stage(url, tag, Some(bytes));
                }
                let mut request = Request::builder()
                    .method("PUT")
                    .uri(url)
                    .header("Content-Type", "application/octet-stream");
                request = if let Some(tag) = tag {
                    request.header("If-Match", tag)
                } else {
                    request.header("If-None-Match", "*")
                };
                if let Some(value) = &auth {
                    request = request.header("Authorization", value.clone());
                }
                let response = agent
                    .run(request.body(bytes).map_err(|_| "Адрес WebDAV")?)
                    .map_err(|e| match e {
                        ureq::Error::StatusCode(code) => format!("WebDAV · HTTP {code}"),
                        _ => "Не удалось подтвердить отправку WebDAV".to_owned(),
                    })?;
                if !matches!(response.status().as_u16(), 200 | 201 | 204) {
                    return Err("WebDAV не подтвердил запись".into());
                }
                Ok(())
            },
            |url| {
                check()?;
                if git.is_some() || s3.is_some() {
                    return Ok(());
                }
                let mut request = Request::builder()
                    .method("MKCOL")
                    .uri(url)
                    .header("If-None-Match", "*");
                if let Some(value) = &auth {
                    request = request.header("Authorization", value.clone());
                }
                let response = agent
                    .run(request.body(()).map_err(|_| "Адрес коллекции WebDAV")?)
                    .map_err(|e| match e {
                        ureq::Error::StatusCode(code) => format!("WebDAV · MKCOL · HTTP {code}"),
                        _ => "Не удалось создать папку WebDAV".to_owned(),
                    })?;
                if response.status().as_u16() != 201 {
                    return Err("WebDAV не подтвердил создание папки".into());
                }
                Ok(())
            },
            |url| {
                check()?;
                if let Some(s3) = &s3 {
                    return s3.absent(url);
                }
                if let Some(git) = &git {
                    git.verify()?;
                    return git.absent(url);
                }
                let mut request = Request::builder()
                    .method("PROPFIND")
                    .uri(url)
                    .header("Depth", "0")
                    .header("Content-Type", "application/xml; charset=utf-8");
                if let Some(value) = &auth {
                    request = request.header("Authorization", value.clone());
                }
                match agent.run(request.body(PROPFIND).map_err(|_| "Адрес WebDAV")?) {
                    Err(ureq::Error::StatusCode(404)) => Ok(()),
                    _ => Err("Сервер не подтвердил отсутствие файла WebDAV".into()),
                }
            },
            |url, tag| {
                check()?;
                if let Some(s3) = &s3 {
                    return s3.remove(url, tag);
                }
                if let Some(git) = &git {
                    return git.stage(url, Some(tag), None);
                }
                let mut request = Request::builder()
                    .method("DELETE")
                    .uri(url)
                    .header("If-Match", tag);
                if let Some(value) = &auth {
                    request = request.header("Authorization", value.clone());
                }
                let response = agent
                    .run(request.body(()).map_err(|_| "Адрес WebDAV")?)
                    .map_err(|e| match e {
                        ureq::Error::StatusCode(code) => format!("WebDAV · DELETE · HTTP {code}"),
                        _ => "Не удалось подтвердить удаление WebDAV".to_owned(),
                    })?;
                if !matches!(response.status().as_u16(), 200 | 204) {
                    return Err("WebDAV не подтвердил удаление".into());
                }
                Ok(())
            },
            &progress,
        )?;
        if let Some(git) = &git {
            check()?;
            git.publish()?;
        }
        Ok::<(), String>(())
    };
    let result = if let [new, old] = transfer.as_slice()
        && old.resolution() == Some(Resolution::Remove)
    {
        if fresh.move_plan(&old.path).as_ref() != Some(&transfer) {
            return Err("План переноса изменился. Повторите сравнение".into());
        }
        if preview {
            endpoint
                .preview_move_links(&local, &login, &mut fresh, &old.path, &progress, check, get)?;
            return Ok(fresh);
        }
        let approved = previous.as_ref().ok_or("Повторите просмотр ссылок")?;
        fresh.verify_move_links(approved, &old.path)?;
        if repair && approved.link_edit_paths().len() == 0 {
            return Err("Нет подтверждённых правок".into());
        }
        apply(&fresh, std::slice::from_ref(new), None)?;
        let copied = compare(Some(&fresh), &transfer)?;
        if !new.confirmed_by(&copied) {
            return Err("Копия по новому пути не подтверждена".into());
        }
        apply(&copied, std::slice::from_ref(old), Some(&new.path))?;
        let moved = compare(Some(&copied), &transfer)?;
        if repair {
            if transfer.iter().any(|t| !t.confirmed_by(&moved)) {
                return Err("Перенос не подтверждён. Ссылки не изменены".into());
            }
            let update = || -> vault::Result<Inventory> {
                endpoint.apply_move_links(
                    policy.as_ref().ok_or("Передача не подтверждена")?,
                    &login,
                    approved,
                    &moved,
                    &old.path,
                    &progress,
                    get,
                )?;
                let updated = compare(Some(&moved), &transfer)?;
                let uploads = approved.link_uploads(&moved, &updated)?;
                apply(&updated, &uploads, None)?;
                let checked = compare(Some(&updated), &uploads)?;
                approved.verify_uploaded_links(&checked)?;
                // Rewriting relative links can change the moved note itself.
                // Its approved post-edit digest then replaces the copy digest.
                if !old.confirmed_by(&checked)
                    || (!approved.will_edit(&new.path) && !new.confirmed_by(&checked))
                {
                    return Err("Результат переноса изменился при правке ссылок".into());
                }
                Ok(checked)
            };
            return update().map_err(|e| {
                format!("Перенос выполнен. Правки ссылок могли примениться частично · {e}")
            });
        } else {
            moved
        }
    } else {
        apply(&fresh, &transfer, None)?;
        compare(Some(&fresh), &transfer)?
    };
    if transfer.iter().any(|t| !t.confirmed_by(&result)) {
        return Err("Совпадение после передачи не подтверждено".into());
    }
    Ok(result)
}

fn field(
    hint: &'static str,
    secret: bool,
    cx: &mut Context<Desk>,
    w: &mut Window,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(w, cx)
            .placeholder(hint)
            .masked(secret)
            .validate(|s, _| s.len() <= 4096 && !s.chars().any(char::is_control))
    })
}

impl Desk {
    pub(super) fn open_webdav(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_remote(Transport::WebDav, w, cx)
    }
    pub(super) fn open_git(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_remote(Transport::Git, w, cx)
    }
    pub(super) fn open_s3(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_remote(Transport::S3, w, cx)
    }
    pub(super) fn open_hosted(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_remote(Transport::Hosted, w, cx)
    }
    fn open_remote(&mut self, transport: Transport, w: &mut Window, cx: &mut Context<Self>) {
        let git = transport == Transport::Git;
        let s3 = transport == Transport::S3;
        let hosted = transport == Transport::Hosted;
        let Some(p) = self.pairing.as_mut() else {
            return;
        };
        if p.peer.is_some() || p.busy || p.choosing || p.remote.is_some() {
            return;
        }
        let lang = self.appearance.language;
        let address = field(
            if hosted {
                "https://sync.example.org:8443/vault/"
            } else if s3 {
                "https://bucket.s3.eu-central-1.amazonaws.com/"
            } else if git {
                "https://server.example/user/notes.git"
            } else {
                "https://server.example/dav/Notes/"
            },
            false,
            cx,
            w,
        );
        address.update(cx, |f, cx| f.focus(w, cx));
        p.remote = Some(Remote {
            hosted,
            address,
            sync_key: field(
                lang.text(
                    "Ключ шифрования · необязательно",
                    "Encryption key · optional",
                ),
                true,
                cx,
                w,
            ),
            key_id: None,
            branch: git.then(|| field(lang.text("Ветка · main", "Branch · main"), false, cx, w)),
            login: field(
                if s3 {
                    "Access key ID"
                } else {
                    lang.text("Имя пользователя", "Username")
                },
                s3,
                cx,
                w,
            ),
            password: field(
                if s3 {
                    "Secret access key"
                } else {
                    lang.text("Пароль приложения", "App password")
                },
                true,
                cx,
                w,
            ),
            s3: s3.then(|| s3::Fields {
                region: field(
                    lang.text("Регион · eu-central-1", "Region · eu-central-1"),
                    false,
                    cx,
                    w,
                ),
                prefix: field(
                    lang.text(
                        "Префикс папки, например Notes/",
                        "Folder prefix, e.g. Notes/",
                    ),
                    false,
                    cx,
                    w,
                ),
                token: field(
                    lang.text(
                        "Временный токен сессии, если есть",
                        "Session token, if applicable",
                    ),
                    true,
                    cx,
                    w,
                ),
            }),
            inventory: None,
            ticket: None,
            selected: None,
            marked: Default::default(),
        });
        p.message.clear();
        p.generation = Generation::default();
        cx.notify();
    }

    fn scan_webdav(&mut self, operation: Operation, w: &mut Window, cx: &mut Context<Self>) {
        let compare = operation != Operation::List;
        let confirmed = !matches!(operation, Operation::List | Operation::Compare);
        let preview = operation == Operation::PreviewMove;
        let repair = operation == Operation::ConfirmWithLinks;
        let Some(p) = self.pairing.as_mut() else {
            return;
        };
        let Some(remote) = &mut p.remote else { return };
        if p.busy
            || remote.composing(cx)
            || remote.selected.is_some() != confirmed
            || (confirmed && remote.inventory.is_none())
        {
            return;
        }
        let moving = matches!(remote.selected.as_deref(), Some([_, old]) if old.resolution()==Some(Resolution::Remove));
        if preview != (moving && remote.move_report().is_none()) {
            return;
        }
        if repair && (!moving || preview || remote.move_report().is_none()) {
            return;
        }
        let edits = remote
            .inventory
            .iter()
            .filter(|_| repair)
            .flat_map(Inventory::link_edit_paths);
        for path in remote
            .selected
            .iter()
            .flatten()
            .map(|t| &t.path)
            .chain(edits)
        {
            if !compare {
                return;
            }
            if self
                .tabs
                .iter()
                .chain(self.linked_sources.values())
                .any(|tab| &tab.n.path == path)
                || self.files_out.contains_key(path)
                || self.file_openings.contains_key(path)
                || self.media_out.contains_key(path)
                || self.grid.file(path).is_some()
                || self.pdf.tabs.iter().any(|t| &t.path == path)
                || self
                    .web
                    .items
                    .iter()
                    .any(|t| t.video.as_ref() == Some(path))
                || self.zoom.as_ref() == Some(path)
                || self.audio.current_path() == Some(path.as_str())
            {
                p.message = format!("Закройте файл перед передачей · {path}");
                cx.notify();
                return;
            }
        }
        let endpoint = match Endpoint::parse(&remote.address.read(cx).value())
            .and_then(|endpoint| endpoint.with_sync_key(&remote.sync_key.read(cx).value()))
        {
            Ok(endpoint) => endpoint,
            Err(error) => {
                p.message = error;
                cx.notify();
                return;
            }
        };
        if remote.inventory.is_some() && remote.key_id.as_deref() != endpoint.key_id() {
            p.message = "Режим защиты изменился. Откройте подключение заново".into();
            cx.notify();
            return;
        }
        remote.key_id = endpoint.key_id().map(str::to_owned);
        if remote.hosted && !endpoint.is_sync_server() {
            p.message = "Укажите адрес CheKak Sync с путём /vault/".into();
            cx.notify();
            return;
        }
        let login = if remote.hosted {
            "ckobs".to_owned()
        } else {
            remote.login.read(cx).value().to_string()
        };
        let branch = remote.branch.as_ref().map(|input| {
            let name = input.read(cx).value().to_string();
            if name.trim().is_empty() {
                "main".to_owned()
            } else {
                name.trim().to_owned()
            }
        });
        let password = remote.password.read(cx).value().to_string();
        let s3_fields = remote.s3.as_ref().map(|f| f.credentials(cx));
        remote.reset_password(self.appearance.language, w, cx);
        let transfer = remote.selected.take();
        let preview_plan = if preview { transfer.clone() } else { None };
        let writing = transfer.is_some() && !preview;
        let removing = transfer
            .as_ref()
            .and_then(|items| items.first())
            .is_some_and(|t| t.resolution() == Some(Resolution::Remove));
        let progress = Arc::new(Progress::default());
        if writing || preview {
            p.progress = Some(progress.clone());
            Self::watch_pair(progress.clone(), cx);
        }
        remote.marked.clear();
        p.writing = writing;
        let previous = remote.inventory.take();
        let selection = self.workspace.pair_selection.clone();
        let local = compare.then(|| self.v.clone());
        let attachments = p.attachments;
        let ticket = Arc::downgrade(remote.ticket.insert(Arc::new(())));
        let expected = ticket.clone();
        p.busy = true;
        p.generation = Generation::default();
        p.message.clear();
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            scan(
                endpoint,
                local,
                transfer,
                operation,
                previous,
                progress,
                login,
                password,
                branch,
                s3_fields,
                selection,
                attachments,
                ticket,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = &mut s.pairing else { return };
                let Some(remote) = &mut p.remote else { return };
                if !remote
                    .ticket
                    .as_ref()
                    .is_some_and(|t| expected.ptr_eq(&Arc::downgrade(t)))
                {
                    return;
                }
                remote.ticket = None;
                p.busy = false;
                p.writing = false;
                p.progress = None;
                p.offset = 0;
                p.generation = Generation::default();
                match result {
                    Ok(inventory) => {
                        remote.inventory = Some(inventory);
                        remote.selected = preview_plan;
                        p.page = 0;
                        if writing {
                            p.message = if repair {
                                "Перенос и выбранные правки ссылок подтверждены на обеих сторонах"
                            } else if removing {
                                "Удаление подтверждено. Копия сохранена для восстановления"
                            } else {
                                "Передача завершена. Содержимое совпадает"
                            }
                            .into();
                        }
                    }
                    Err(error) if writing => {
                        p.message =
                            format!("{error}. Запись могла завершиться. Повторите сравнение.")
                    }
                    Err(error) => p.message = error,
                }
                if writing {
                    s.v = Arc::new((*s.v).clone());
                    s.refresh_visible_graphs(cx);
                    s.refresh(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn webdav_body(&self, p: &Panel, remote: &Remote, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let git = remote.branch.is_some();
        let transport = if remote.hosted {
            "CheKak Sync"
        } else if git {
            "Git"
        } else if remote.is_s3() {
            "S3"
        } else {
            "WebDAV"
        };
        let mut body = div().flex().flex_col().gap_2();
        if remote.inventory.is_some() || p.busy {
            body = body.child(div().text_sm().child(if let Some(id) = &remote.key_id {
                format!(
                    "{} · {id}",
                    lang.text("Содержимое зашифровано · ключ", "Encrypted contents · key")
                )
            } else {
                lang.text("Без шифрования содержимого", "Contents are not encrypted")
                    .to_owned()
            }));
        }
        if let Some(fields) = &remote.s3
            && remote.inventory.is_some()
        {
            let prefix = fields.prefix.read(cx).value();
            body = body.child(format!(
                "S3 · {} · /{}",
                fields.region.read(cx).value(),
                prefix
            ));
        }
        if let Some(branch) = &remote.branch
            && let Some(commit) = remote
                .inventory
                .as_ref()
                .and_then(|i| i.git_commit.as_ref())
        {
            let name = branch.read(cx).value();
            body = body.child(format!(
                "Git · {} · {}",
                if name.trim().is_empty() {
                    "main"
                } else {
                    name.trim()
                },
                &commit[..12]
            ));
        }
        if p.busy {
            if let Some(job) = &p.progress {
                let status = job.status();
                if status.phase == Phase::Finishing {
                    return body
                        .child(lang.text("Сверка результата…", "Checking transferred files…"));
                }
                let message = if status.total == 0 {
                    if p.writing {
                        lang.text("Проверка очереди…", "Checking queue…").to_owned()
                    } else {
                        lang.text("Проверка ссылок…", "Reviewing links…").to_owned()
                    }
                } else {
                    format!("{} / {} · {}", status.done, status.total, status.path)
                };
                let mut busy = body.child(message);
                if job.stopping() {
                    busy = busy.child(lang.text("Остановка…", "Stopping…"));
                } else {
                    let stop = job.clone();
                    busy =
                        busy.child(
                            div()
                                .id("stop-dav")
                                .cursor_pointer()
                                .text_color(self.accent())
                                .child(lang.text(
                                    "Остановить после текущего файла",
                                    "Stop after current file",
                                ))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    stop.stop();
                                    cx.notify();
                                })),
                        );
                }
                return busy;
            }
            return body.child(if p.writing {
                lang.text(
                    "Сверка и передача файлов…",
                    "Verifying and transferring files…",
                )
            } else {
                lang.text("Получение списка и версий…", "Reading files and versions…")
            });
        }
        if let Some(inv) = &remote.inventory {
            if let Some(selected) = &remote.selected {
                let bytes = selected.iter().map(Transfer::bytes).sum::<u64>();
                let removing = selected
                    .first()
                    .is_some_and(|t| t.resolution() == Some(Resolution::Remove));
                let moving =
                    selected.len() == 2 && selected[1].resolution() == Some(Resolution::Remove);
                let preview = moving && remote.move_report().is_none();
                let can_repair = moving && !preview && inv.link_edit_paths().len() > 0;
                let title = if preview {
                    lang.text("Проверить ссылки", "Review links")
                } else if moving {
                    lang.text("Перенести без правки ссылок", "Move without editing links")
                } else if removing {
                    lang.text("Подтвердить удаление", "Confirm deletion")
                } else {
                    lang.text("Подтвердить передачу", "Confirm transfer")
                };
                if git {
                    body=body.child(lang.text(
                        "Изменения на сервере создадут коммиты и будут отправлены в указанную ветку. Удалённые данные останутся в истории Git.",
                        "Remote changes create commits and push to the displayed branch. Deleted data stays in Git history."));
                }
                let count = selected.len();
                let mut review = body
                    .child(if lang == vault::UiLanguage::Ru {
                        format!("Передача файлов · {count} · {bytes} байт")
                    } else {
                        format!("File transfer · {count} · {bytes} bytes")
                    })
                    .child(remote.address.read(cx).value().to_string())
                    .child(if moving {
                        lang.text("Сначала копируются и сверяются данные по новому пути. Затем старый файл сохраняется для восстановления и удаляется. Правка ссылок доступна отдельно для совпадающих версий.","Copy and verify the new path, then archive and remove the old file. Matching versions can be updated separately.")
                    } else if removing {
                        lang.text("Перед удалением заметка сохраняется в корзине, вложение — в истории восстановления.","Before deletion the note is saved in Trash or the attachment in recovery history.")
                    } else {lang.text("Отсутствующие папки будут созданы.","Missing folders will be created.")});
                for selected_file in selected {
                    let Some(file) = inv.files.get(&selected_file.path) else {
                        return review;
                    };
                    if let Some(choice) = selected_file.resolution() {
                        let local_missing = file.restore_direction() == Some(Direction::Download);
                        if file.comparison == vault::pair::webdav::Comparison::Conflict {
                            review = review.child(lang.text(
                                "Конфликт. Будет создана недостающая копия из текущей версии. Сохранившийся файл останется без изменений.",
                                "Conflict. Recreate the missing copy from the current version and leave the surviving file unchanged.",
                            ));
                        }
                        if moving {
                            review = review
                                .child(lang.text("Убрать старый путь", "Remove old path"))
                                .child(selected_file.path.clone());
                            continue;
                        }
                        let action = match (choice, local_missing) {
                            (Resolution::Remove, true) => lang.text(
                                "Удалить последнюю копию на сервере",
                                "Delete remaining server copy",
                            ),
                            (Resolution::Remove, false) => lang.text(
                                "Удалить последнюю местную копию",
                                "Delete remaining local copy",
                            ),
                            (Resolution::Restore, true) => lang
                                .text("Восстановить здесь с сервера", "Restore here from server"),
                            (Resolution::Restore, false) => {
                                lang.text("Восстановить на сервере", "Restore on server")
                            }
                        };
                        review = review.child(action).child(selected_file.path.clone());
                        continue;
                    }
                    if let Some(copy) = &file.preserve_as {
                        review = review.child(lang.text("Сохранить местную версию рядом, затем скачать серверную версию по исходному пути.","Preserve the local version alongside the original, then download the server version to the original path."))
                            .child(copy.clone()).child(selected_file.path.clone());
                        continue;
                    }
                    let action = match (
                        file.direction(),
                        file.size.is_some() && file.local_size.is_some(),
                    ) {
                        (Some(Direction::Upload), true) => {
                            lang.text("Заменить на сервере", "Replace remote")
                        }
                        (Some(Direction::Upload), false) => {
                            lang.text("Создать на сервере", "Create remote")
                        }
                        (Some(Direction::Download), true) => {
                            lang.text("Заменить здесь", "Replace local")
                        }
                        (Some(Direction::Download), false) => {
                            lang.text("Создать здесь", "Create local")
                        }
                        _ => return review,
                    };
                    review = review.child(
                        div()
                            .flex()
                            .gap_2()
                            .child(action)
                            .child(selected_file.path.clone()),
                    );
                }
                if preview {
                    review = review.child(lang.text(
                        "Просмотр проверит Markdown на принимающей стороне. Для подтверждения потребуется повторный ввод пароля.",
                        "Preview Markdown on the receiving side. Enter your password again to confirm.",
                    ));
                }
                if let Some(report) = remote.move_report() {
                    let receiver = if report.planned_moves[1] > 0 {
                        transport
                    } else {
                        lang.text("Местная папка", "Local folder")
                    };
                    review = review.child(format!("{} · {receiver} · {} / {}",lang.text("Ссылки", "Links"),p.page+1,report.entries.len().div_ceil(LINK_ROWS).max(1)))
                        .child(format!("{} {} · {} {} · {} {} · {} {} · {} {}",
                            lang.text("Проверено", "Scanned"),report.scanned,
                            lang.text("возможных правок","possible edits"),report.changes,
                            lang.text("предупреждений","warnings"),report.warnings,
                            lang.text("пропущено","skipped"),report.skipped,
                            lang.text("скрыто строк","omitted rows"),report.omitted))
                        .child(lang.text("Только файлы из сравнения. Исключения и непроверенные файлы могут влиять на разрешение ссылок.",
                            "Compared files only. Excluded and unverified files can affect link resolution."));
                    if can_repair {
                        review = review.child(format!("{} · {}",lang.text("К исправлению на обеих сторонах, заметок","Notes eligible for edits on both sides"),inv.link_edit_paths().len()))
                            .child(lang.text("Правки сохранятся на компьютере и отправятся по HTTPS. История зависит от настроек восстановления. При сбое часть правок может остаться только на этом компьютере.",
                                "Changes are saved locally and uploaded over HTTPS. History depends on recovery settings. On failure some edits may remain local."));
                    }
                    for entry in report
                        .entries
                        .iter()
                        .skip(p.page * LINK_ROWS)
                        .take(LINK_ROWS)
                    {
                        let mut row = div()
                            .flex()
                            .flex_col()
                            .py_2()
                            .gap_1()
                            .border_b_1()
                            .border_color(self.selected())
                            .child(format!(
                                "{} · {} {} · {} {}",
                                entry.path,
                                lang.text("правок", "edits"),
                                entry.changes,
                                lang.text("предупреждений", "warnings"),
                                entry.warnings
                            ));
                        let name = if entry.moved_note {
                            &selected[0].path
                        } else {
                            &entry.path
                        };
                        row = row.child(div().text_sm().text_color(self.accent()).child(
                            if inv.will_edit(name) {
                                lang.text("К исправлению", "Eligible for update")
                            } else {
                                lang.text("Только просмотр", "Preview only")
                            },
                        ));
                        for example in &entry.examples {
                            row = row.child(div().text_sm().child(example.clone()));
                        }
                        for warning in &entry.notices {
                            row = row.child(
                                div()
                                    .text_sm()
                                    .text_color(self.accent())
                                    .child(warning.clone()),
                            );
                        }
                        if entry.truncated {
                            row = row.child(lang.text("Примеры сокращены", "Examples truncated"));
                        }
                        review = review.child(row);
                    }
                }
                return review
                    .child(if remote.key_id.is_some() {
                        lang.text("Содержимое шифруется на устройстве. Сервер видит имена, папки и размеры. Для восстановления нужен тот же ключ.",
                            "Files are encrypted on this device. Names, folders and sizes remain visible. Recovery requires the same key.")
                    } else { lang.text(
                        "Передача по HTTPS без сквозного шифрования. Сервер видит содержимое.",
                        "HTTPS without end-to-end encryption. The server sees the contents.",
                    )})
                    .child(remote.secret_inputs())
                    .when(can_repair, |view| view.child(
                        div().id("repair-webdav").cursor_pointer().rounded_md().px_3().py_2()
                            .bg(self.accent()).text_color(rgb(0xffffff))
                            .child(lang.text("Перенести и исправить ссылки на обеих сторонах", "Move and update links on both sides"))
                            .on_click(cx.listener(|s, _, w, cx| s.scan_webdav(Operation::ConfirmWithLinks, w, cx)))
                    ))
                    .child(
                        div()
                            .id("confirm-webdav")
                            .cursor_pointer()
                            .rounded_md()
                            .px_3()
                            .py_2()
                            .bg(self.accent())
                            .text_color(rgb(0xffffff))
                            .child(title)
                            .on_click(cx.listener(move |s, _, w, cx| s.scan_webdav(if preview {Operation::PreviewMove} else {Operation::Confirm}, w, cx))),
                    );
            }
            let count = inv.files.len();
            let folders = inv.folders;
            let skipped = inv.skipped;
            let mut rows = body.child(if lang == vault::UiLanguage::Ru {
                format!(
                    "Строк {count} · папок {transport} {folders} · пропущено на сервере {skipped}"
                )
            } else {
                format!(
                    "Rows {count} · {transport} folders {folders} · skipped on server {skipped}"
                )
            });
            if inv.deleted_both > 0 {
                rows = rows.child(format!(
                    "{} · {}",
                    lang.text("Удалены с обеих сторон", "Deleted on both sides"),
                    inv.deleted_both
                ));
            }
            if inv.compared && remote.marked.is_empty() {
                rows = rows.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(div().min_w_0().flex_1().child(remote.secret_inputs()))
                        .child(
                            div()
                                .id("dav-refresh")
                                .cursor_pointer()
                                .text_color(self.accent())
                                .child(lang.text("Продолжить сравнение", "Refresh comparison"))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    if s.pairing
                                        .as_ref()
                                        .and_then(|p| p.remote.as_ref())
                                        .is_some_and(|r| r.selected.is_none())
                                    {
                                        s.scan_webdav(Operation::Compare, w, cx)
                                    }
                                })),
                        ),
                );
            }
            if inv.compared {
                let mut controls = div().flex().flex_wrap().gap_2();
                let selected = remote.marked.len();
                let pending = inv
                    .files
                    .values()
                    .any(|f| f.interrupted && f.direction().is_some());
                for (id, label) in [
                    (0, lang.text("Выбрать страницу", "Select page")),
                    (1, lang.text("Из очереди", "Select pending")),
                    (2, lang.text("Снять выбор", "Clear selection")),
                    (3, lang.text("Проверить выбор…", "Review selection…")),
                ] {
                    if (id == 1 && !pending) || (id >= 2 && selected == 0) {
                        continue;
                    }
                    controls = controls.child(div().id(("dav-batch",id as usize)).cursor_pointer()
                        .text_color(self.accent()).child(label)
                        .on_click(cx.listener(move |s,_,w,cx| {
                            let Some(p) = &mut s.pairing else {return};
                            let Some(r) = &mut p.remote else {return};
                            let Some(inv) = r.inventory.as_ref() else {return};
                            if p.busy || r.selected.is_some() {return;}
                            p.message.clear();
                            match id {
                                0 | 1 => {
                                    if id==1 {r.marked.clear();}
                                    let (start,limit) = if id==0 {(p.offset,60)} else {(0,inv.files.len())};
                                    let mut bytes = r.marked.iter().filter_map(|path|inv.transfer(path)).map(|t|t.bytes()).sum::<u64>();
                                    for (name,file) in inv.files.iter().skip(start).take(limit) {
                                        if (id==1 && !file.interrupted) || r.marked.contains(name) {continue;}
                                        let Some(t) = inv.transfer(name) else {continue};
                                        if r.marked.len()>=MAX_BATCH || bytes + t.bytes()>MAX_BYTES {
                                            p.message="Выбрана часть файлов. Предел очереди — 256 файлов и 512 МиБ".into();
                                            break;
                                        }
                                        bytes += t.bytes();
                                        r.marked.insert(name.clone());
                                    }
                                }
                                2 => r.marked.clear(),
                                _ => {
                                    let plan = r.marked.iter().map(|name|inv.transfer(name)).collect::<Option<Vec<_>>>();
                                    if let Some(plan)=plan && !plan.is_empty() {
                                        r.selected=Some(plan);
                                        r.reset_password(s.appearance.language,w,cx);
                                r.password.update(cx,|f,cx|f.focus(w,cx));
                                    }
                                }
                            }
                            p.generation=Generation::default();
                            cx.notify();
                        })));
                }
                rows = rows.child(controls.child(format!("{selected} / {MAX_BATCH}")));
            }
            for (i, (name, file)) in inv.files.iter().skip(p.offset).take(60).enumerate() {
                use vault::pair::webdav::Comparison::*;
                let label = match file.comparison {
                    Listed => "",
                    LocalOnly => lang.text("Только здесь", "Local only"),
                    RemoteOnly => lang.text("Только на сервере", "Remote only"),
                    Equal => lang.text("Совпадают", "Equal"),
                    Different => lang.text("Нет общей версии", "No common version"),
                    LocalChanged => lang.text("Изменён здесь", "Local edit"),
                    RemoteChanged => lang.text("Изменён на сервере", "Remote edit"),
                    LocalDeleted => lang.text("Удалён здесь", "Local deletion"),
                    RemoteDeleted => lang.text("Удалён на сервере", "Remote deletion"),
                    Conflict => match file.restore_direction() {
                        Some(Direction::Download) => {
                            lang.text("Конфликт · нет здесь", "Conflict · missing locally")
                        }
                        Some(Direction::Upload) => {
                            lang.text("Конфликт · нет на сервере", "Conflict · missing remotely")
                        }
                        None => lang.text("Конфликт", "Conflict"),
                    },
                    Draft => lang.text("Черновик", "Draft"),
                    Unverified => lang.text("Не проверено", "Unverified"),
                };
                let size = file
                    .size
                    .or(file.local_size)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "—".into());
                let mut row = div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(name.clone()))
                    .child(label)
                    .child(size);
                if file.interrupted {
                    row = row.child(lang.text("Не завершено", "Pending"));
                }
                if let Some(direction) = file.direction() {
                    let path = name.clone();
                    let action = match direction {
                        Direction::Upload => lang.text("Отправить…", "Upload…"),
                        Direction::Download => lang.text("Скачать…", "Download…"),
                    };
                    let toggle = name.clone();
                    row = row.child(
                        div()
                            .id(("dav-toggle", i))
                            .cursor_pointer()
                            .text_color(self.accent())
                            .child(if remote.marked.contains(name) {
                                "☑"
                            } else {
                                "☐"
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let Some(p) = &mut s.pairing else { return };
                                let Some(r) = &mut p.remote else { return };
                                if p.busy || r.selected.is_some() {
                                    return;
                                }
                                let Some(inv) = &r.inventory else { return };
                                p.message.clear();
                                if !r.marked.remove(&toggle)
                                    && let Some(t) = inv.transfer(&toggle)
                                {
                                    let total = r
                                        .marked
                                        .iter()
                                        .filter_map(|path| inv.transfer(path))
                                        .map(|t| t.bytes())
                                        .sum::<u64>();
                                    if r.marked.len() >= MAX_BATCH || total + t.bytes() > MAX_BYTES
                                    {
                                        p.message = "Предел очереди — 256 файлов и 512 МиБ".into();
                                    } else {
                                        r.marked.insert(toggle.clone());
                                    }
                                }
                                p.generation = Generation::default();
                                cx.notify();
                            })),
                    );
                    row = row.child(
                        div()
                            .id(("webdav-row", i))
                            .cursor_pointer()
                            .text_color(self.accent())
                            .child(action)
                            .on_click(cx.listener(move |s, _, w, cx| {
                                let Some(p) = &mut s.pairing else { return };
                                let Some(r) = &mut p.remote else { return };
                                if p.busy || r.selected.is_some() {
                                    return;
                                }
                                r.selected = r
                                    .inventory
                                    .as_ref()
                                    .and_then(|inv| inv.transfer(&path))
                                    .map(|t| vec![t]);
                                r.reset_password(s.appearance.language, w, cx);
                                r.password.update(cx, |f, cx| f.focus(w, cx));
                                p.generation = Generation::default();
                                p.message.clear();
                                cx.notify();
                            })),
                    );
                }
                if file.preserve_as.is_some() {
                    let path = name.clone();
                    row = row.child(
                        div()
                            .id(("dav-preserve", i))
                            .cursor_pointer()
                            .text_color(self.accent())
                            .child(lang.text("Сохранить обе…", "Keep both…"))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                let Some(p) = &mut s.pairing else { return };
                                let Some(r) = &mut p.remote else { return };
                                if p.busy || r.selected.is_some() {
                                    return;
                                }
                                r.selected = r
                                    .inventory
                                    .as_ref()
                                    .and_then(|inv| inv.preserve(&path))
                                    .map(|t| vec![t]);
                                r.reset_password(s.appearance.language, w, cx);
                                r.password.update(cx, |f, cx| f.focus(w, cx));
                                p.generation = Generation::default();
                                p.message.clear();
                                cx.notify();
                            })),
                    );
                }
                if file.restore_direction().is_some() {
                    if let Some(target) = inv.moves.get(name) {
                        let path = name.clone();
                        row = row.child(
                            div()
                                .id(("move-dav", i))
                                .cursor_pointer()
                                .text_color(self.accent())
                                .child(format!("{} → {target}", lang.text("Перенести", "Move")))
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    let Some(p) = &mut s.pairing else { return };
                                    let Some(r) = &mut p.remote else { return };
                                    if p.busy || r.selected.is_some() || r.composing(cx) {
                                        return;
                                    }
                                    r.selected =
                                        r.inventory.as_ref().and_then(|inv| inv.move_plan(&path));
                                    r.reset_password(s.appearance.language, w, cx);
                                    r.password.update(cx, |f, cx| f.focus(w, cx));
                                    p.generation = Generation::default();
                                    p.message.clear();
                                    cx.notify();
                                })),
                        );
                    }
                    for (id, choice, label) in [
                        (
                            "restore-dav",
                            Resolution::Restore,
                            lang.text("Восстановить…", "Restore…"),
                        ),
                        (
                            "remove-dav",
                            Resolution::Remove,
                            lang.text("Удалить…", "Delete…"),
                        ),
                    ] {
                        if inv.resolve_missing(name, choice).is_none() {
                            continue;
                        }
                        let path = name.clone();
                        row = row.child(
                            div()
                                .id((id, i))
                                .cursor_pointer()
                                .text_color(self.accent())
                                .child(label)
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    let Some(p) = &mut s.pairing else { return };
                                    let Some(r) = &mut p.remote else { return };
                                    if p.busy || r.selected.is_some() || r.composing(cx) {
                                        return;
                                    }
                                    r.selected = r
                                        .inventory
                                        .as_ref()
                                        .and_then(|inv| inv.resolve_missing(&path, choice))
                                        .map(|t| vec![t]);
                                    r.reset_password(s.appearance.language, w, cx);
                                    r.password.update(cx, |f, cx| f.focus(w, cx));
                                    p.generation = Generation::default();
                                    p.message.clear();
                                    cx.notify();
                                })),
                        );
                    }
                }
                rows = rows.child(row);
            }
            return rows;
        }
        if remote.hosted {
            body=body.child(lang.text(
                "Укажите адрес собственного сервера CheKak Sync с путём /vault/ и пароль. Имя пользователя ckobs. Сервер хранит версии и удаления отдельно от рабочего хранилища.",
                "Enter your CheKak Sync server URL ending in /vault/ and the password. The username is ckobs. The server stores file versions and deletions separately from your working vault."));
        }
        if remote.is_s3() {
            body=body.child(lang.text(
                "Укажите адрес бакета по HTTPS, регион и при необходимости префикс. Пустой префикс охватывает весь бакет. Сервер должен поддерживать условные запись и удаление. Секретный ключ и временный токен вводятся заново для каждой операции.",
                "Enter the HTTPS bucket URL, region and optional prefix. An empty prefix covers the whole bucket. Conditional writes and deletes are required. Re-enter the secret and session token for each operation."));
        }
        if git {
            body=body.child(lang.text(
                "Git for Windows x64 · HTTPS. Список и сравнение загружают снимок существующей ветки во временную папку, включая исключённые объекты. Рабочая копия не создаётся. Укажите логин и токен для закрытого репозитория.",
                "Git for Windows x64 · HTTPS. Listing and comparing fetch the existing branch snapshot into temporary storage, including excluded objects. No checkout. Enter a username and token for private repositories."));
        }
        body.child(lang.text(
            "Сравнение читает файлы до 32 МиБ каждый и 512 МиБ суммарно. Общие версии запоминаются в профиле. Передача только после подтверждения.",
            "Compare reads files up to 32 MiB each and 512 MiB total. Common versions are saved in your profile. Transfers require confirmation.",
        )).child(Input::new(&remote.address))
            .when_some(remote.branch.as_ref(), |v,b| v.child(Input::new(b)))
            .when_some(remote.s3.as_ref(), |v,f| v.child(Input::new(&f.region)).child(Input::new(&f.prefix)))
            .when(!remote.hosted, |v| v.child(Input::new(&remote.login)))
            .child(remote.secret_inputs())
            .child(Input::new(&remote.sync_key).mask_toggle())
            .child(div().id("new-sync-key").cursor_pointer().text_color(self.accent())
                .child(lang.text("Создать ключ для новой папки","Generate key for a new folder"))
                .on_click(cx.listener(|s,_,w,cx| {
                    let Some(p) = &mut s.pairing else {return};
                    let Some(remote)=&p.remote else {return};
                    if p.busy || remote.inventory.is_some() || remote.composing(cx) {return;}
                    let lang=s.appearance.language;
                    if remote.sync_key.read(cx).value().is_empty() {
                        match vault::pair::webdav::generate_sync_key() {
                            Ok(key)=>{
                                remote.sync_key.update(cx,|field,cx|{
                                    field.set_masked(true,w,cx);
                                    field.set_value(key,w,cx);
                                    field.focus(w,cx);
                                });
                                p.message=lang.text("Покажите и сохраните ключ отдельно. Без него восстановить файлы не удастся.",
                                    "Reveal and save this key separately. Recovery requires it.").into();
                            }
                            Err(e)=>p.message=e,
                        }
                    } else {
                        p.message=lang.text("В поле уже есть ключ. Сохраните его перед заменой.",
                            "A key is already present. Save it before replacing it.").into();
                    }
                    cx.notify();
                })))
            .child(div().text_sm().child(lang.text(
                "Сохраните ключ отдельно и введите его на всех устройствах. Начните с пустой папки на сервере. Без ключа сервер видит содержимое.",
                "Save the key separately and enter it on all devices. Start with an empty remote folder. Without a key the server can read file contents.")))
            .child(div().text_sm().child(if p.attachments {
                lang.text("Markdown и вложения", "Markdown and attachments")
            } else {
                lang.text("Только Markdown", "Markdown only")
            }))
            .child(div().id("scan-webdav").cursor_pointer().rounded_md().px_3().py_2()
                .bg(self.accent()).text_color(rgb(0xffffff))
                .child(lang.text("Получить список", "List files"))
                .on_click(cx.listener(|s, _, w, cx| s.scan_webdav(Operation::List,w,cx))))
            .child(div().id("compare-webdav").cursor_pointer().rounded_md().px_3().py_2()
                .bg(self.accent()).text_color(rgb(0xffffff))
                .child(lang.text("Сравнить с этой папкой", "Compare with this vault"))
                .on_click(cx.listener(|s, _, w, cx| s.scan_webdav(Operation::Compare,w,cx))))
    }
}
